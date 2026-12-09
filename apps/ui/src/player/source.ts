// What the player screen hands the engine with a stream: tokens, subtitles and what's playing.
import { itemImageUrl, type ImageKind, type ItemDetail, type SubtitleTrack } from "@truckbed/api-client";
import { episodeLabel, joinMeta } from "@/lib/format";
import { subtitleLabel } from "./labels";
import type { PlayerMetadata, PlayerSubtitle } from "./types";

/** A URL with the playback's stream token (`ShellBridge.streamToken`), or as is without one. */
export function withToken(url: string, token: string | null | undefined): string {
  if (!token) return url;
  return `${url}${url.includes("?") ? "&" : "?"}st=${encodeURIComponent(token)}`;
}

/**
 * Whether the server draws a track into the picture: an image track the engine can't draw
 * itself (no `nativeUrl`), or a text track the viewer asked to burn in (original styling).
 */
export function burnsIn(track: SubtitleTrack, burn: boolean): boolean {
  return track.format === "image" ? !track.nativeUrl : burn;
}

/** The subtitles the engine can draw: WebVTT for text tracks, the original file where it draws that format (`nativeUrl`). */
export function engineSubtitles(tracks: SubtitleTrack[], token: string | null | undefined): PlayerSubtitle[] {
  return tracks.flatMap((x): PlayerSubtitle[] => {
    const base = { key: x.key, language: x.language ?? undefined, label: subtitleLabel(x) };
    if (x.nativeUrl) return [{ ...base, url: withToken(x.nativeUrl, token), format: /\.sup$/i.test(x.nativeUrl) ? "pgs" : "ass" }];
    return x.format === "text" && x.url ? [{ ...base, url: withToken(x.url, token) }] : [];
  });
}

/** What's playing, for a shell's lock screen and media notification. */
export function mediaMetadata(item: ItemDetail): PlayerMetadata {
  const series = item.parents.find((p) => p.kind === "series");
  const season = item.parents.find((p) => p.kind === "season");
  const subtitle =
    item.kind === "episode" ? joinMeta([series?.title, episodeLabel(season?.indexNumber, item.indexNumber, item.indexNumberEnd)]) : item.year ? String(item.year) : "";
  const kinds: ImageKind[] = item.kind === "episode" ? ["thumb", "poster", "backdrop"] : ["poster", "thumb", "backdrop"];
  const artworkUrl = kinds.map((k) => itemImageUrl(item, k, 512, window.location.origin)).find(Boolean) ?? undefined;
  return { title: item.title, ...(subtitle ? { subtitle } : {}), ...(artworkUrl ? { artworkUrl } : {}) };
}
