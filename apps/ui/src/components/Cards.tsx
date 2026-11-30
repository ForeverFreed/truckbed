import type { ItemSummary } from "@nitrate/api-client";
import { Link } from "wouter";
import { episodeLabel, formatRuntime } from "../lib/format";
import { Artwork } from "./Artwork";

export function progressFraction(item: Pick<ItemSummary, "userData" | "runtimeMs">): number {
  const { positionMs, played } = item.userData;
  if (played || !positionMs || !item.runtimeMs) return 0;
  return Math.min(1, positionMs / item.runtimeMs);
}

export function ProgressBar({ value, label }: { value: number; label?: string }) {
  if (value <= 0) return null;
  return (
    <div
      className="progress"
      role="progressbar"
      aria-label={label ?? "Watched"}
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={Math.round(value * 100)}
    >
      <div className="progress-fill" style={{ width: `${value * 100}%` }} />
    </div>
  );
}

/** Watched check or unplayed-episode count. */
export function WatchBadge({ item }: { item: ItemSummary }) {
  if (item.kind === "series" || item.kind === "season") {
    if (item.unplayedCount > 0)
      return (
        <span className="badge" title={`${item.unplayedCount} unwatched`}>
          {item.unplayedCount}
          <span className="sr-only"> unwatched</span>
        </span>
      );
    if (item.childCount > 0)
      return (
        <span className="badge badge-check" title="Watched">
          ✓<span className="sr-only">Watched</span>
        </span>
      );
    return null;
  }
  if (!item.userData.played) return null;
  return (
    <span className="badge badge-check" title="Watched">
      ✓<span className="sr-only">Watched</span>
    </span>
  );
}

export function cardSubtitle(item: ItemSummary): string {
  if (item.kind === "episode") return episodeLabel(null, item.indexNumber, item.indexNumberEnd);
  if (item.kind === "season") return item.childCount ? `${item.childCount} episodes` : "";
  return item.year ? String(item.year) : "";
}

export function PosterCard({ item, width = 320 }: { item: ItemSummary; width?: number }) {
  const sub = cardSubtitle(item);
  return (
    <Link href={`/item/${item.id}`} className="card-link poster-card">
      <div className="card-media">
        <Artwork item={item} kind="poster" width={width} shape="poster" sublabel={sub} />
        <WatchBadge item={item} />
        <ProgressBar value={progressFraction(item)} />
      </div>
      <span className="card-title" title={item.title}>
        {item.title}
      </span>
      <span className="card-sub">{sub || "\u00a0"}</span>
    </Link>
  );
}

/** 16:9 card for "Continue watching": resumes playback directly. */
export function LandscapeCard({ item }: { item: ItemSummary }) {
  const kind = item.kind === "episode" ? "thumb" : "backdrop";
  const fraction = progressFraction(item);
  const sub =
    item.kind === "episode"
      ? episodeLabel(null, item.indexNumber, item.indexNumberEnd)
      : [item.year, formatRuntime(item.runtimeMs)].filter(Boolean).join(" · ");
  const left = item.runtimeMs ? formatRuntime(item.runtimeMs - item.userData.positionMs) : "";
  return (
    <Link href={`/play/${item.id}`} className="card-link landscape-card" aria-label={`Resume ${item.title}`}>
      <div className="card-media">
        <Artwork item={item} kind={kind} width={480} shape="wide" sublabel={sub} />
        <span className="play-overlay" aria-hidden="true">
          ▶
        </span>
        <ProgressBar value={fraction} />
      </div>
      <span className="card-title" title={item.title}>
        {item.title}
      </span>
      <span className="card-sub">{[sub, left && `${left} left`].filter(Boolean).join(" · ") || "\u00a0"}</span>
    </Link>
  );
}
