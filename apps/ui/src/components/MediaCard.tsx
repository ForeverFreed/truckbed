import type { ItemSummary } from "@nitrate/api-client";
import { Check, Play } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import { i18n } from "@/i18n";
import { episodeLabel, formatRemaining, formatRuntime, joinMeta } from "@/lib/format";
import { Artwork, type ArtShape } from "./Artwork";
import { Icon } from "./Icon";
import s from "./MediaCard.module.css";

/** Fraction watched, for the progress bar (0 when unstarted or finished). */
export function progressOf(item: Pick<ItemSummary, "userData" | "runtimeMs">): number {
  const { positionMs, played } = item.userData;
  if (played || !positionMs || !item.runtimeMs) return 0;
  return Math.min(1, positionMs / item.runtimeMs);
}

/** 3px accent bar along the artwork's bottom edge (DESIGN.md §6.2). */
export function ProgressBar({ value }: { value: number }) {
  const { t } = useTranslation();
  if (value <= 0) return null;
  return (
    <span
      className={s.progress}
      role="progressbar"
      aria-label={t("media.progress")}
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={Math.round(value * 100)}
    >
      <span className={s.progressFill} style={{ transform: `scaleX(${value})` }} />
    </span>
  );
}

/** Watched check, or the unplayed count for a series/season (top right). */
function WatchOverlay({ item }: { item: ItemSummary }) {
  const { t } = useTranslation();
  if (item.kind === "series" || item.kind === "season") {
    if (item.unplayedCount > 0)
      return (
        <span className={s.count}>
          {item.unplayedCount}
          <span className={s.srOnly}> {t("media.unwatched", { count: item.unplayedCount })}</span>
        </span>
      );
    if (item.childCount === 0) return null;
  } else if (!item.userData.played) return null;
  return (
    <span className={s.check}>
      <Icon icon={Check} size="sm" />
      <span className={s.srOnly}>{t("media.watched")}</span>
    </span>
  );
}

/** The secondary line under a card: year, or "S2 · E5", or a season's episode count. */
export function cardSubtitle(item: ItemSummary): string {
  if (item.kind === "episode") return episodeLabel(null, item.indexNumber, item.indexNumberEnd);
  if (item.kind === "season") return item.childCount ? i18n.t("media.episodes", { count: item.childCount }) : "";
  return item.year ? String(item.year) : "";
}

/**
 * A media card (DESIGN.md §6.2): artwork, then the title on one line (full title in a
 * tooltip) and one secondary line. Overlays: watched/unplayed (top right) and progress.
 * Hover/focus scales it slightly and shows a play hint.
 */
export function MediaCard({
  item,
  shape = "poster",
  width,
  to,
  subtitle,
  playHint,
}: {
  item: ItemSummary;
  shape?: ArtShape;
  /** Rendered width in CSS px, for the image request. */
  width: number;
  to?: string;
  subtitle?: string;
  /** Show the play button on hover (cards that start playback). */
  playHint?: boolean;
}) {
  const sub = subtitle ?? cardSubtitle(item);
  const imageKind = shape === "poster" ? "poster" : item.kind === "episode" ? "thumb" : "backdrop";
  return (
    <Link to={to ?? `/item/${item.id}`} className={s.card} title={item.title}>
      <span className={s.media}>
        <Artwork item={item} kind={imageKind} shape={shape} width={width} />
        <WatchOverlay item={item} />
        <ProgressBar value={progressOf(item)} />
        {playHint && (
          <span className={s.play} aria-hidden="true">
            <Icon icon={Play} size="lg" />
          </span>
        )}
      </span>
      <span className={s.title}>{item.title}</span>
      <span className={s.sub}>{sub || "\u00a0"}</span>
    </Link>
  );
}

/** "Continue watching" card: 16:9, resumes directly, shows time left. */
export function ResumeCard({ item, width }: { item: ItemSummary; width: number }) {
  const left = item.runtimeMs ? formatRemaining(item.runtimeMs - item.userData.positionMs) : "";
  const sub =
    item.kind === "episode"
      ? joinMeta([episodeLabel(null, item.indexNumber, item.indexNumberEnd), left])
      : joinMeta([item.year, left || formatRuntime(item.runtimeMs)]);
  return <MediaCard item={item} shape="landscape" width={width} to={`/play/${item.id}`} subtitle={sub} playHint />;
}