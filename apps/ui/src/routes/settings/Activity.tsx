import type { ActiveSession } from "@truckbed/api-client";
import { Square } from "lucide-react";
import { useState } from "react";
import { useTranslation } from "react-i18next";
import { useNavigate } from "react-router";
import { useActivity, useLibraries, useLibraryMutations, usePlaybackSessions, useStopSession } from "@/api/queries";
import { Badge } from "@/components/Badge";
import { Button } from "@/components/Button";
import { DataTable, type Column } from "@/components/DataTable";
import { ConfirmDialog } from "@/components/Dialog";
import { FormError } from "@/components/Field";
import { Section } from "@/components/Page";
import { Delayed, SkeletonText } from "@/components/Skeleton";
import { SpokenLabel } from "@/components/SpokenLabel";
import { EmptyState, ErrorState } from "@/components/States";
import { toast } from "@/components/Toast";
import "@/i18n/admin";
import { errorText } from "@/lib/errors";
import { episodeLabel, formatClock, formatDate, joinMeta } from "@/lib/format";
import { useCan } from "@/lib/session";
import { settle } from "@/lib/settle";
import { IndexProgress } from "@/routes/admin/IndexProgress";
import { ScanProgress } from "@/routes/admin/ScanProgress";
import shared from "@/styles/shared.module.css";
import { ServerPage } from "./ServerPage";
import s from "./Ops.module.css";

/**
 * Server → Activity (DESIGN.md §9 "long-running work", §10): library scans with determinate
 * progress and the full library index with Pause / Resume (for `manage_libraries`), and what's
 * playing right now, direct play included (for `manage_users`): who, on which device, from
 * where, since when and how, with a way to stop a stream. Updates live (events), polling as a
 * fallback.
 */

const GPU = /vaapi|nvenc|qsv|amf|videotoolbox|v4l2|cuda/i;

/** What the player last said it was doing: the word and its badge tone. */
const STATES = {
  playing: { label: "admin.activity.playing", tone: "success" },
  paused: { label: "admin.activity.paused", tone: "neutral" },
  buffering: { label: "admin.activity.buffering", tone: "info" },
} as const satisfies Record<ActiveSession["state"], unknown>;

export function titleOf(x: ActiveSession): string {
  return x.seriesTitle ? joinMeta([x.seriesTitle, episodeLabel(x.seasonNumber, x.episodeNumber), x.itemTitle]) : (x.itemTitle ?? "");
}

export default function Activity() {
  const { t } = useTranslation();
  const navigate = useNavigate();
  // Scans and the index are library work; what's playing belongs to whoever manages users.
  const seesLibraryWork = useCan("manage_libraries");
  const seesPlayback = useCan("manage_users");
  const activity = useActivity(seesLibraryWork);
  const libraries = useLibraries();
  const lm = useLibraryMutations();
  const sessions = usePlaybackSessions(seesPlayback);
  const stop = useStopSession();
  const [stopping, setStopping] = useState<ActiveSession | null>(null);
  const [visible, setVisible] = useState(["what", "who", "state", "device", "how", "quality", "speed", "progress", "stop"]);
  const list = libraries.data ?? [];
  const nameOf = (id: number) => list.find((l) => l.id === id)?.name ?? "";
  const busy = Boolean(activity.data?.running || activity.data?.queued.length);
  const lastScan = Math.max(0, ...list.map((l) => l.lastScanAt ?? 0));

  const columns: Column<ActiveSession>[] = [
    { id: "what", label: t("activity.colWhat"), width: 260, required: true, render: (x) => <span className={s.truncate} title={titleOf(x)}>{titleOf(x)}</span> },
    { id: "who", label: t("activity.colWho"), width: 130, render: (x) => x.username ?? "" },
    { id: "state", label: t("admin.activity.colState"), width: 120, render: (x) => <Badge tone={STATES[x.state].tone}>{t(STATES[x.state].label)}</Badge> },
    {
      id: "device",
      label: t("admin.activity.colDevice"),
      width: 200,
      render: (x) => {
        const device = joinMeta([x.device || t("admin.activity.unnamedDevice"), x.client]);
        return (
          <span className={s.truncate} title={device}>
            {device}
          </span>
        );
      },
    },
    {
      id: "address",
      label: t("admin.activity.colAddress"),
      width: 160,
      mono: true,
      render: (x) =>
        x.address ? (
          <span className={s.truncate} title={x.address}>
            {x.address}
          </span>
        ) : (
          <span className={shared.muted}>{t("admin.activity.noAddress")}</span>
        ),
    },
    { id: "started", label: t("admin.activity.colStarted"), width: 150, render: (x) => <span title={new Date(x.startedAt).toLocaleString()}>{formatDate(x.startedAt)}</span> },
    {
      id: "how",
      label: t("activity.colHow"),
      width: 170,
      render: (x) =>
        x.mode === "direct"
          ? t("activity.direct")
          : x.mode === "remux"
            ? t("activity.remux")
            : t("activity.transcode", { device: GPU.test(x.encoder) ? t("activity.gpu") : t("activity.cpu") }),
    },
    {
      id: "quality",
      label: t("activity.colQuality"),
      width: 90,
      align: "end",
      render: (x) => {
        // The file as it is: no rendition to name.
        if (x.mode === "direct") return t("admin.activity.original");
        const r = x.renditions.find((r) => r.id === x.rendition);
        return r?.height ? `${r.height}p` : "";
      },
    },
    {
      id: "speed",
      label: t("activity.colSpeed"),
      width: 130,
      align: "end",
      render: (x) => {
        if (x.mode === "direct") return <span className={shared.muted}>{t("admin.activity.notConverting")}</span>;
        if (x.speed === null || x.speed === undefined) return "";
        const slow = x.renditions.find((r) => r.id === x.rendition)?.slow || (x.speed < 1 && !x.throttled);
        return (
          <span className={s.speed}>
            {slow && <Badge tone="warning">{t("activity.slow")}</Badge>}
            {t("activity.speed", { speed: x.speed.toFixed(1) })}
          </span>
        );
      },
    },
    {
      id: "progress",
      label: t("activity.colProgress"),
      width: 160,
      align: "end",
      render: (x) =>
        x.positionMs !== null && x.positionMs !== undefined
          ? x.runtimeMs
            ? t("activity.position", { at: formatClock(x.positionMs), total: formatClock(x.runtimeMs) })
            : formatClock(x.positionMs)
          : "",
    },
    {
      id: "stop",
      label: t("activity.colStop"),
      width: 100,
      required: true,
      render: (x) => (
        <Button
          size="sm"
          variant="danger"
          icon={Square}
          onClick={(e) => {
            e.stopPropagation();
            setStopping(x);
          }}
          onKeyDown={(e) => e.stopPropagation()}
        >
          <SpokenLabel spoken={x.username ? t("activity.stopFor", { title: titleOf(x), user: x.username }) : t("activity.stopForTitle", { title: titleOf(x) })}>
            {t("activity.stop")}
          </SpokenLabel>
        </Button>
      ),
    },
  ];

  return (
    <ServerPage
      title={t("server.activity")}
      actions={
        seesLibraryWork &&
        list.length > 0 && (
          <span id="setting-scan-all">
            <Button onClick={() => settle(lm.scanAll.mutateAsync(), () => {}, (e) => toast({ title: errorText(e), tone: "error" }))} loading={lm.scanAll.isPending}>
              {t("admin.libraries.scanAll")}
            </Button>
          </span>
        )
      }
    >
      {seesLibraryWork && (
        <Section title={t("activity.scans")} id="activity-scans">
          {activity.error && !activity.data ? (
            <ErrorState error={activity.error} onRetry={() => void activity.refetch()} />
          ) : busy ? (
            <ScanProgress activity={activity.data} nameOf={nameOf} />
          ) : (
            <p className={shared.mutedSmall}>{lastScan ? t("activity.idleSince", { when: formatDate(lastScan) }) : t("activity.idle")}</p>
          )}
        </Section>
      )}
      {seesLibraryWork && activity.data && (
        <Section title={t("admin.index.title")} id="activity-index">
          <IndexProgress index={activity.data.index} />
        </Section>
      )}
      {seesPlayback && (
        <Section title={t("activity.playbackTitle")} id="setting-playback">
          {sessions.error && !sessions.data ? (
            <ErrorState error={sessions.error} onRetry={() => void sessions.refetch()} />
          ) : !sessions.data ? (
            <Delayed>
              <SkeletonText lines={3} />
            </Delayed>
          ) : sessions.data.length === 0 ? (
            <EmptyState title={t("activity.nothingPlaying")}>{t("activity.nothingPlayingHelp")}</EmptyState>
          ) : (
            <DataTable
              label={t("activity.playbackTitle")}
              columns={columns}
              visible={visible}
              onVisibleChange={setVisible}
              count={sessions.data.length}
              rowAt={(i) => sessions.data[i]}
              rowKey={(x) => x.id}
              onRowOpen={(x) => void navigate(`/item/${x.itemId}`)}
              storageKey="activity-sessions"
            />
          )}
        </Section>
      )}
      <ConfirmDialog
        open={stopping !== null}
        onOpenChange={(o) => {
          if (!o) {
            setStopping(null);
            stop.reset();
          }
        }}
        title={t("activity.stopTitle", { title: stopping ? titleOf(stopping) : "", user: stopping?.username ?? "" })}
        consequence={t("activity.stopConsequence")}
        confirmLabel={t("activity.stop")}
        busy={stop.isPending}
        error={stop.error ? <FormError>{errorText(stop.error)}</FormError> : null}
        onConfirm={() =>
          stopping &&
          settle(stop.mutateAsync(stopping.id), () => {
            toast({ title: t("activity.stopped", { title: titleOf(stopping) }) });
            setStopping(null);
          })
        }
      />
    </ServerPage>
  );
}
