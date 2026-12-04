import Hls, { PlaylistLevelType } from "hls.js/light";
import type { PlayerError, PlayerLevel } from "./types";

/** The part of hls.js the web player uses. */
export type HlsHandle = {
  destroy(): void;
  /** Resumes loading after a fatal network error; what's buffered stays. */
  startLoad(): void;
  levels: PlayerLevel[];
  currentLevel: number;
  autoLevelEnabled: boolean;
  autoLevelCapping: number;
};

/**
 * Plays an HLS master playlist in `video` through hls.js (Media Source Extensions). Lives in
 * its own module so hls.js and this glue load only when a browser needs them (`./web.ts`).
 */
export function attachHls(
  video: HTMLVideoElement,
  url: string,
  startSec: number,
  on: { switched(level: number): void; levels(): void; error(e: PlayerError): void },
): HlsHandle {
  // startLevel -1: start on the rendition the bandwidth estimate allows, not the first
  // listed (the best, which may be a 4K transcode the server can't encode in realtime; the
  // player's encoder feedback then keeps Auto off it).
  const hls = new Hls({ startPosition: startSec, startLevel: -1, maxBufferLength: 30, backBufferLength: 30 });
  hls.on(Hls.Events.ERROR, (_event, data) => {
    if (data.fatal) on.error({ kind: data.type === Hls.ErrorTypes.NETWORK_ERROR ? "network" : "unsupported", detail: data.details });
  });
  // Picking a quality (`currentLevel`) makes hls.js flush the whole buffer, the frames being
  // played included, and load the new rendition there. Media Source then resumes the picture only
  // at the next keyframe after the playhead: under a remux, whose segments are the source's GOPs
  // (often 10 s), the old picture froze until then. Seeking in place once the new rendition
  // covers the playhead restarts decoding from its keyframe before.
  let resync = false;
  hls.on(Hls.Events.BUFFER_FLUSHING, (_event, data) => {
    const t = video.currentTime;
    if (data.type !== "audio" && video.readyState > 0 && data.startOffset <= t && data.endOffset > t) resync = true;
  });
  hls.on(Hls.Events.FRAG_BUFFERED, (_event, data) => {
    if (!resync || data.id !== PlaylistLevelType.MAIN) return;
    const t = video.currentTime;
    const b = video.buffered;
    for (let i = 0; i < b.length; i++) {
      if (b.start(i) <= t && t < b.end(i)) {
        resync = false;
        video.currentTime = t;
        return;
      }
    }
  });
  hls.on(Hls.Events.MANIFEST_PARSED, () => on.levels());
  hls.on(Hls.Events.LEVEL_SWITCHED, (_event, data) => on.switched(data.level));
  hls.loadSource(url);
  hls.attachMedia(video);
  return hls;
}
