import type { LogLevel, LogLine } from "@truckbed/api-client";
import { useVirtualizer } from "@tanstack/react-virtual";
import { Download, Pause, Play, Search as SearchIcon } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { useSearchParams } from "react-router";
import { useLogStream } from "@/api/events";
import { useLogs } from "@/api/queries";
import { Button } from "@/components/Button";
import { TextInput } from "@/components/Field";
import { Icon } from "@/components/Icon";
import { Select } from "@/components/Select";
import { Delayed, SkeletonText } from "@/components/Skeleton";
import { EmptyState, ErrorState } from "@/components/States";
import { toast } from "@/components/Toast";
import { cx } from "@/lib/cx";
import { formatNumber } from "@/lib/format";
import { ServerPage } from "./ServerPage";
import { SettingsForm } from "./SettingsForm";
import s from "./Ops.module.css";

/**
 * Server → Logs (DESIGN.md §10): a live tail of the server log. Mono, virtualized, level
 * filter and text search in the URL (`?level=`, `?text=`), Pause (keeps collecting), Download,
 * click a line to copy it. Follows new lines only while you're at the bottom.
 */

const LEVELS: LogLevel[] = ["trace", "debug", "info", "warn", "error"];
const RANK: Record<LogLevel, number> = { trace: 0, debug: 1, info: 2, warn: 3, error: 4 };
/** Lines kept on screen (the server keeps about as many). */
const CAP = 5000;
const ALL = "all";

const pad = (n: number, w = 2) => String(n).padStart(w, "0");
function clock(ms: number) {
  const d = new Date(ms);
  return `${pad(d.getHours())}:${pad(d.getMinutes())}:${pad(d.getSeconds())}.${pad(d.getMilliseconds(), 3)}`;
}
const lineText = (l: LogLine) => `${new Date(l.at).toISOString()} ${l.level.toUpperCase().padEnd(5)} ${l.target}: ${l.message}`;

export default function Logs() {
  const { t } = useTranslation();
  const [params, setParams] = useSearchParams();
  const rawLevel = params.get("level");
  const level = LEVELS.includes(rawLevel as LogLevel) ? (rawLevel as LogLevel) : undefined;
  const text = params.get("text") ?? "";
  const [typed, setTyped] = useState(text);

  // The search box updates the URL (and the server query) once typing pauses.
  useEffect(() => {
    if (typed === text) return;
    const timer = window.setTimeout(
      () =>
        setParams(
          (p) => {
            const n = new URLSearchParams(p);
            if (typed.trim()) n.set("text", typed.trim());
            else n.delete("text");
            return n;
          },
          { replace: true },
        ),
      300,
    );
    return () => window.clearTimeout(timer);
  }, [typed, text, setParams]);

  const setLevel = (v: string) =>
    setParams(
      (p) => {
        const n = new URLSearchParams(p);
        if (v === ALL) n.delete("level");
        else n.set("level", v);
        return n;
      },
      { replace: true },
    );

  return (
    <ServerPage title={t("server.logs")}>
      <div className={s.toolbar}>
        <div className={s.levelPicker}>
          <Select
            aria-label={t("logs.level")}
            value={level ?? ALL}
            onValueChange={setLevel}
            options={[
              { value: ALL, label: t("logs.levelAll") },
              { value: "debug", label: t("logs.levelDebug") },
              { value: "info", label: t("logs.levelInfo") },
              { value: "warn", label: t("logs.levelWarn") },
              { value: "error", label: t("logs.levelError") },
            ]}
          />
        </div>
        <div className={s.find}>
          <Icon icon={SearchIcon} size="sm" className={s.findIcon} />
          <TextInput
            type="search"
            className={s.findInput}
            aria-label={t("logs.search")}
            placeholder={t("logs.searchPlaceholder")}
            value={typed}
            onChange={(e) => setTyped(e.target.value)}
          />
        </div>
      </div>
      <LogView
        key={`${level ?? ""}|${text}`}
        level={level}
        text={text}
        onClear={() => {
          setTyped("");
          setParams(new URLSearchParams(), { replace: true });
        }}
      />
      <SettingsForm category="logs" page="logs" title={t("logs.settings")} />
    </ServerPage>
  );
}

function LogView({ level, text, onClear }: { level: LogLevel | undefined; text: string; onClear: () => void }) {
  // A mutable virtualizer instance: opt out of the compiler's memoization (as DataTable does).
  "use no memo";
  const { t } = useTranslation();
  const initial = useLogs(level, text);
  const [live, setLive] = useState<LogLine[]>([]);
  const [pausedAt, setPausedAt] = useState<number | null>(null);
  // Resume was pressed on this page: the status line says so (it stays empty until then).
  const [resumed, setResumed] = useState(false);
  const scroller = useRef<HTMLDivElement>(null);
  const atBottom = useRef(true);
  const needle = text.toLowerCase();

  useLogStream(
    (line) => {
      if (level && RANK[line.level] < RANK[level]) return;
      if (needle && !`${line.target} ${line.message}`.toLowerCase().includes(needle)) return;
      setLive((prev) => (prev.length >= CAP ? [...prev.slice(prev.length - CAP + 1), line] : [...prev, line]));
    },
    () => {
      // Reconnected: lines may have been missed, start over from the server's buffer.
      setLive([]);
      void initial.refetch();
    },
  );

  const base = initial.data ?? [];
  const lastSeq = base.length ? base[base.length - 1]!.seq : -1;
  const merged = [...base, ...live.filter((l) => l.seq > lastSeq)];
  const all = merged.length > CAP ? merged.slice(merged.length - CAP) : merged;
  const shown = pausedAt === null ? all : all.filter((l) => l.seq <= pausedAt);
  const waiting = all.length - shown.length;

  // eslint-disable-next-line react-hooks/incompatible-library -- this component opts out of memoization ("use no memo")
  const virtualizer = useVirtualizer({
    count: shown.length,
    getScrollElement: () => scroller.current,
    estimateSize: () => 24,
    overscan: 30,
  });

  // Follow new lines, but only while already at the bottom (reading back stays put).
  useEffect(() => {
    if (atBottom.current && shown.length > 0) virtualizer.scrollToIndex(shown.length - 1, { align: "end" });
  }, [shown.length, virtualizer]);

  const copy = async (l: LogLine) => {
    try {
      await navigator.clipboard.writeText(lineText(l));
      toast({ title: t("common.copied") });
    } catch {
      toast({ title: t("common.copyFailed"), tone: "error" });
    }
  };

  const download = () => {
    const blob = new Blob([shown.map(lineText).join("\n") + "\n"], { type: "text/plain" });
    const url = URL.createObjectURL(blob);
    const a = document.createElement("a");
    a.href = url;
    a.download = "truckbed.log";
    document.body.appendChild(a);
    a.click();
    a.remove();
    window.setTimeout(() => URL.revokeObjectURL(url), 1000);
  };

  if (initial.error && !initial.data) return <ErrorState error={initial.error} onRetry={() => void initial.refetch()} />;
  if (!initial.data)
    return (
      <Delayed>
        <SkeletonText lines={8} />
      </Delayed>
    );

  return (
    <div className={s.logs} id="setting-log">
      <div className={s.logBar}>
        <p className={s.muted}>
          {pausedAt !== null
            ? t("logs.paused", { count: waiting, formatted: formatNumber(waiting) })
            : t("logs.count", { count: shown.length, formatted: formatNumber(shown.length) })}
        </p>
        {/* Announces Pause and Resume only: the count above changes with every line. */}
        <p className="visually-hidden" role="status">
          {pausedAt !== null ? t("logs.statePaused") : resumed ? t("logs.stateLive") : ""}
        </p>
        <div className={s.logActions}>
          {pausedAt === null ? (
            <Button size="sm" icon={Pause} onClick={() => setPausedAt(all.length ? all[all.length - 1]!.seq : 0)}>
              {t("logs.pause")}
            </Button>
          ) : (
            <Button size="sm" icon={Play} onClick={() => {
                setPausedAt(null);
                setResumed(true);
              }}
            >
              {t("logs.resume")}
            </Button>
          )}
          <Button size="sm" icon={Download} onClick={download} disabled={shown.length === 0}>
            {t("logs.download")}
          </Button>
        </div>
      </div>
      {shown.length === 0 ? (
        level || text ? (
          <EmptyState
            title={t("logs.noMatches")}
            action={
              <Button variant="secondary" onClick={onClear}>
                {t("library.clearFilters")}
              </Button>
            }
          />
        ) : (
          <EmptyState title={t("logs.empty")} />
        )
      ) : (
        <div
          ref={scroller}
          className={s.scroller}
          role="region"
          aria-label={t("logs.title")}
          tabIndex={-1}
          onScroll={(e) => {
            const el = e.currentTarget;
            atBottom.current = el.scrollHeight - el.scrollTop - el.clientHeight < 32;
          }}
        >
          <div className={s.lines} style={{ blockSize: virtualizer.getTotalSize() }}>
            {virtualizer.getVirtualItems().map((v) => {
              const l = shown[v.index]!;
              return (
                <button
                  key={l.seq}
                  type="button"
                  data-index={v.index}
                  ref={virtualizer.measureElement}
                  className={cx(s.line, l.level === "error" && s.lineError)}
                  style={{ transform: `translateY(${v.start}px)` }}
                  title={t("logs.copyLine")}
                  onClick={() => void copy(l)}
                >
                  <span className={s.time}>{clock(l.at)}</span>
                  <span className={cx(s.level, l.level === "error" && s.error, l.level === "warn" && s.warn)}>{l.level.toUpperCase()}</span>
                  <span className={s.target}>{l.target}</span>
                  <span className={s.message}>{l.message}</span>
                </button>
              );
            })}
          </div>
        </div>
      )}
    </div>
  );
}
