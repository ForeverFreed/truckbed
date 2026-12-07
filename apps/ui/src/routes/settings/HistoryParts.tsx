import type { PlayMode } from "@truckbed/api-client";
import { Trash2 } from "lucide-react";
import { useState } from "react";
import { useTranslation } from "react-i18next";
import { useNavigate, useSearchParams } from "react-router";
import { PERIODS, useClearHistory, useHistory, useRemoveEntry, useStatistics, type HistoryEntry, type Period, type Whose } from "@/api/history";
import { Button } from "@/components/Button";
import { DataTable, type Column } from "@/components/DataTable";
import { ConfirmDialog } from "@/components/Dialog";
import { FormError } from "@/components/Field";
import { Section } from "@/components/Page";
import { Select } from "@/components/Select";
import { Delayed, SkeletonText } from "@/components/Skeleton";
import { SpokenLabel } from "@/components/SpokenLabel";
import { EmptyState, ErrorState } from "@/components/States";
import { toast } from "@/components/Toast";
import { errorText } from "@/lib/errors";
import { episodeLabel, formatBitrate, formatDate, formatNumber, formatRuntime, joinMeta } from "@/lib/format";
import { i18n } from "@/i18n";
import { settle } from "@/lib/settle";
import { useMediaQuery } from "@/lib/useMediaQuery";
import shared from "@/styles/shared.module.css";
import s from "./History.module.css";
import "@/i18n/account";

/**
 * A watch history and its statistics (DESIGN.md §11): what My settings → History shows for the
 * signed-in user and Server → Statistics for one user. The period lives in the URL (`?days=`).
 */

/** The period in the URL: `?days=7|30|90`, anything else is all time. */
export function usePeriod(): [Period, (p: Period) => void] {
  const [params, setParams] = useSearchParams();
  const raw = Number(params.get("days"));
  const period = PERIODS.find((p) => p !== null && p === raw) ?? null;
  const set = (p: Period) =>
    setParams(
      (prev) => {
        const next = new URLSearchParams(prev);
        if (p === null) next.delete("days");
        else next.set("days", String(p));
        return next;
      },
      { replace: true },
    );
  return [period, set];
}

export function PeriodPicker({ period, onChange }: { period: Period; onChange: (p: Period) => void }) {
  const { t } = useTranslation();
  const label = (p: Period) =>
    p === 7 ? t("watchHistory.days7") : p === 30 ? t("watchHistory.days30") : p === 90 ? t("watchHistory.days90") : t("watchHistory.allTime");
  return (
    <Select
      aria-label={t("watchHistory.period")}
      value={String(period ?? "all")}
      onValueChange={(v) => onChange(PERIODS.find((p) => String(p ?? "all") === v) ?? null)}
      options={PERIODS.map((p) => ({ value: String(p ?? "all"), label: label(p) }))}
    />
  );
}

const METHODS = {
  direct: "watchHistory.direct",
  remux: "watchHistory.remux",
  transcode: "watchHistory.transcode",
} as const satisfies Record<PlayMode, string>;

/** "Dark · S1 E2 · Lies", or the movie's title. */
export function entryTitle(e: Pick<HistoryEntry, "title" | "seriesTitle" | "seasonNumber" | "episodeNumber">): string {
  return e.seriesTitle ? joinMeta([e.seriesTitle, episodeLabel(e.seasonNumber, e.episodeNumber), e.title]) : e.title;
}

/** A share of the largest value, as a bar: plain numbers stay next to it. */
function Bars({ rows, label }: { rows: { key: string; label: string; value: number; text: string }[]; label: string }) {
  const max = Math.max(1, ...rows.map((r) => r.value));
  return (
    <ul className={s.bars} aria-label={label}>
      {rows.map((r) => (
        <li key={r.key} className={s.barRow}>
          <span className={s.barLabel} title={r.label}>
            {r.label}
          </span>
          <span className={s.barTrack} aria-hidden="true">
            <span className={s.barFill} style={{ inlineSize: `${(r.value / max) * 100}%` }} />
          </span>
          <span className={s.barValue}>{r.text}</span>
        </li>
      ))}
    </ul>
  );
}

/** Time spent playing: "1h 52m", "Under 1m", "0m". */
export function playedText(ms: number): string {
  if (ms <= 0) return i18n.t("watchHistory.noTime");
  return ms < 60_000 ? i18n.t("watchHistory.underMinute") : formatRuntime(ms);
}

/** Plays, time watched, play methods, devices, buffering and (with file details) the bitrate. */
export function StatisticsPanel({ whose, period }: { whose: Whose; period: Period }) {
  const { t } = useTranslation();
  const stats = useStatistics(whose, period);
  if (stats.error && !stats.data) return <ErrorState error={stats.error} onRetry={() => void stats.refetch()} />;
  if (!stats.data)
    return (
      <Delayed>
        <SkeletonText lines={4} />
      </Delayed>
    );
  const d = stats.data;
  if (d.plays === 0) return <EmptyState title={t("watchHistory.nothingTitle")}>{t("watchHistory.nothingBody")}</EmptyState>;
  const playsAndTime = (plays: number, ms: number) => t("watchHistory.playsAndTime", { plays: t("watchHistory.playsCount", { count: plays }), time: playedText(ms) });
  return (
    <div className={s.stats}>
      <dl className={s.figures}>
        <div className={s.figure}>
          <dt className={s.figureLabel}>{t("watchHistory.plays")}</dt>
          <dd className={s.figureValue}>{formatNumber(d.plays)}</dd>
        </div>
        <div className={s.figure}>
          <dt className={s.figureLabel}>{t("watchHistory.timeWatched")}</dt>
          <dd className={s.figureValue}>{playedText(d.playedMs)}</dd>
        </div>
        <div className={s.figure}>
          <dt className={s.figureLabel}>{t("watchHistory.buffering")}</dt>
          <dd className={s.figureValue}>{formatNumber(d.bufferingCount)}</dd>
        </div>
        {d.bitrate !== null && d.bitrate !== undefined && (
          <div className={s.figure}>
            <dt className={s.figureLabel}>{t("watchHistory.bitrate")}</dt>
            <dd className={s.figureValue}>{formatBitrate(d.bitrate)}</dd>
          </div>
        )}
      </dl>
      <div className={s.breakdowns}>
        <div className={s.breakdown}>
          <h3 className={s.breakdownTitle}>{t("watchHistory.howTitle")}</h3>
          <Bars
            label={t("watchHistory.howTitle")}
            rows={d.playMethods.map((m) => ({ key: m.playMethod, label: t(METHODS[m.playMethod]), value: m.plays, text: playsAndTime(m.plays, m.playedMs) }))}
          />
        </div>
        <div className={s.breakdown}>
          <h3 className={s.breakdownTitle}>{t("watchHistory.devicesTitle")}</h3>
          <Bars
            label={t("watchHistory.devicesTitle")}
            rows={d.devices.map((x) => {
              const name = joinMeta([x.device || t("me.unnamedDevice"), x.client]);
              return { key: `${x.device}\n${x.client}`, label: name, value: x.plays, text: playsAndTime(x.plays, x.playedMs) };
            })}
          />
        </div>
      </div>
    </div>
  );
}

/**
 * The history, newest first, more loading as it scrolls; Remove per entry and Clear history,
 * each behind a confirmation that says what else it resets. `name`: whose it is, when it isn't
 * the signed-in user's. `locked`: why the signed-in user can't change it (an account beyond
 * their own role, DESIGN.md §2.4); the controls stay, disabled.
 */
export function HistorySection({ whose, name, id, locked }: { whose: Whose; name?: string; id: string; locked?: string }) {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const history = useHistory(whose);
  const remove = useRemoveEntry(whose);
  const clear = useClearHistory(whose);
  const [removing, setRemoving] = useState<HistoryEntry | null>(null);
  const [clearing, setClearing] = useState(false);
  // Phones start with the title and Remove; the columns menu adds the rest.
  const phone = !useMediaQuery("(min-width: 600px)");
  const [visible, setVisible] = useState(() => (phone ? ["what", "remove"] : ["what", "when", "watched", "device", "how", "remove"]));
  const entries = history.data?.pages.flatMap((p) => p.entries) ?? [];
  const more = Boolean(history.hasNextPage);
  const loadMore = (last: number) => {
    if (last >= entries.length - 10 && more && !history.isFetchingNextPage) void history.fetchNextPage();
  };

  const columns: Column<HistoryEntry>[] = [
    {
      id: "what",
      label: t("watchHistory.colTitle"),
      width: phone ? 180 : 240,
      required: true,
      render: (e) => (
        <span className={s.truncate} title={entryTitle(e)}>
          {entryTitle(e)}
        </span>
      ),
    },
    { id: "when", label: t("watchHistory.colWhen"), width: 110, render: (e) => <span title={new Date(e.startedAt).toLocaleString()}>{formatDate(e.startedAt)}</span> },
    { id: "watched", label: t("watchHistory.colWatched"), width: 90, align: "end", render: (e) => playedText(e.playedMs) },
    {
      id: "device",
      label: t("watchHistory.colDevice"),
      width: 160,
      render: (e) => {
        const device = joinMeta([e.device || t("me.unnamedDevice"), e.client]);
        return (
          <span className={s.truncate} title={device}>
            {device}
          </span>
        );
      },
    },
    { id: "how", label: t("watchHistory.colHow"), width: 110, render: (e) => t(METHODS[e.playMethod]) },
    {
      id: "remove",
      label: t("watchHistory.colRemove"),
      width: 110,
      required: true,
      render: (e) => (
        <Button
          size="sm"
          variant="danger"
          icon={Trash2}
          disabled={Boolean(locked)}
          onClick={(ev) => {
            ev.stopPropagation();
            setRemoving(e);
          }}
          onKeyDown={(ev) => ev.stopPropagation()}
        >
          <SpokenLabel spoken={t("watchHistory.removeNamed", { title: entryTitle(e) })}>{t("watchHistory.remove")}</SpokenLabel>
        </Button>
      ),
    },
  ];

  return (
    <Section
      title={t("watchHistory.list")}
      id={id}
      actions={
        entries.length > 0 && (
          <span id={`${id}-clear`}>
            <Button variant="danger" disabled={Boolean(locked)} onClick={() => setClearing(true)}>
              {t("watchHistory.clear")}
            </Button>
          </span>
        )
      }
    >
      {locked && entries.length > 0 && <p className={shared.mutedSmall}>{locked}</p>}
      {history.error && !history.data ? (
        <ErrorState error={history.error} onRetry={() => void history.refetch()} />
      ) : !history.data ? (
        <Delayed>
          <SkeletonText lines={5} />
        </Delayed>
      ) : entries.length === 0 ? (
        <EmptyState title={t("watchHistory.emptyTitle")}>{t("watchHistory.emptyBody")}</EmptyState>
      ) : (
        <>
          <DataTable
            label={t("watchHistory.list")}
            columns={columns}
            visible={visible}
            onVisibleChange={setVisible}
            // A last row stands for the next page while there is one.
            count={entries.length + (more ? 1 : 0)}
            rowAt={(i) => entries[i]}
            rowKey={(e) => e.id}
            onRowOpen={(e) => {
              if (e.itemId) void navigate(`/item/${e.itemId}`);
            }}
            onRangeChange={(_, last) => loadMore(last)}
            storageKey="watch-history"
          />
          {history.isFetchNextPageError && (
            <p className={shared.mutedSmall}>
              <Button size="sm" onClick={() => void history.fetchNextPage()}>
                {t("common.retry")}
              </Button>
            </p>
          )}
        </>
      )}
      <ConfirmDialog
        open={removing !== null}
        onOpenChange={(o) => {
          if (!o) {
            setRemoving(null);
            remove.reset();
          }
        }}
        title={t("watchHistory.removeTitle", { title: removing ? entryTitle(removing) : "" })}
        consequence={t("watchHistory.removeBody")}
        confirmLabel={t("watchHistory.remove")}
        busy={remove.isPending}
        error={remove.error ? <FormError>{errorText(remove.error)}</FormError> : null}
        onConfirm={() =>
          removing &&
          settle(remove.mutateAsync(removing.id), () => {
            toast({ title: t("watchHistory.removed", { title: entryTitle(removing) }) });
            setRemoving(null);
          })
        }
      />
      <ConfirmDialog
        open={clearing}
        onOpenChange={(o) => {
          setClearing(o);
          if (!o) clear.reset();
        }}
        title={name ? t("watchHistory.clearTitleFor", { name }) : t("watchHistory.clearTitle")}
        consequence={t("watchHistory.clearBody")}
        confirmLabel={t("watchHistory.clear")}
        busy={clear.isPending}
        error={clear.error ? <FormError>{errorText(clear.error)}</FormError> : null}
        onConfirm={() =>
          settle(clear.mutateAsync(), () => {
            toast({ title: t("watchHistory.cleared") });
            setClearing(false);
          })
        }
      />
    </Section>
  );
}
