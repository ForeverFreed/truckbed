import type { ClientCapabilities } from "@truckbed/api-client";
import { shell } from "./index";

/**
 * What this device can play, so the server only converts what's needed. The browser's codec
 * strings are probed with Media Source Extensions (what hls.js plays through), or with the
 * video element where MSE is missing (native HLS, e.g. Safari/iOS). A shell with its own
 * player gets that detection and extends or replaces it (`ShellBridge.playbackCapabilities`).
 */
export function detectCapabilities(): ClientCapabilities {
  const detected = browserCapabilities();
  const own = shell?.playbackCapabilities?.(detected);
  return own ? onlyKnown(own, detected) : detected;
}

/**
 * A shell's answer without the fields the API doesn't have (`known` has every one it has). A
 * shell can be newer than this UI, and the server refuses a request with a field it doesn't know.
 */
const onlyKnown = (own: ClientCapabilities, known: ClientCapabilities) =>
  Object.fromEntries(Object.entries(own).filter(([field]) => field in known)) as ClientCapabilities;

/** What the player needs of a Media Source Extensions implementation here. */
type MediaSourceKind = { isTypeSupported(type: string): boolean };

/**
 * The Media Source Extensions HLS plays through (hls.js, `@/player`), picked the way hls.js
 * picks them: `ManagedMediaSource` where the browser has it (Safari 17+, the only kind an
 * iPhone has), else `MediaSource`. `null` without either: the browser's own HLS player plays.
 */
export function mediaSource(): MediaSourceKind | null {
  const w = window as { MediaSource?: MediaSourceKind; ManagedMediaSource?: MediaSourceKind };
  return w.ManagedMediaSource ?? w.MediaSource ?? null;
}

function browserCapabilities(): ClientCapabilities {
  const video = document.createElement("video");
  const MSE = mediaSource();
  const nativeHls = video.canPlayType("application/vnd.apple.mpegurl") !== "";
  const supports = (mime: string) => (MSE ? MSE.isTypeSupported(mime) : video.canPlayType(mime) !== "");
  const mp4 = (codecs: string) => supports(`video/mp4; codecs="${codecs}"`);

  const videoCodecs = [
    mp4("avc1.640028") && "h264",
    (mp4("hvc1.1.6.L120.90") || mp4("hev1.1.6.L120.90")) && "hevc",
    mp4("av01.0.08M.08") && "av1",
    supports('video/webm; codecs="vp9"') && "vp9",
  ].filter((c): c is string => Boolean(c));
  const audioCodecs = [
    mp4("mp4a.40.2") && "aac",
    supports("audio/mpeg") && "mp3",
    mp4("opus") && "opus",
    mp4("flac") && "flac",
    mp4("ac-3") && "ac3",
    mp4("ec-3") && "eac3",
  ].filter((c): c is string => Boolean(c));
  const containers = ["mp4", video.canPlayType("video/webm") !== "" && "webm"].filter((c): c is string => Boolean(c));
  // HDR needs a display that shows it and 10-bit decoding.
  const hdr =
    window.matchMedia?.("(dynamic-range: high)").matches === true &&
    (mp4("hvc1.2.4.L153.B0") || mp4("av01.0.13M.10"));

  return {
    containers,
    videoCodecs,
    audioCodecs,
    hls: nativeHls || Boolean(MSE),
    hdr,
    maxHeight: null,
    maxBitrate: null,
    // Browsers play surround AAC but most listen in stereo; keep downmixing on the server.
    maxAudioChannels: 2,
    // hls.js changes codec mid-stream with `SourceBuffer.changeType`, which WebKitGTK lacks;
    // without Media Source Extensions the browser's own HLS player handles it.
    codecSwitch: !MSE || (typeof SourceBuffer !== "undefined" && "changeType" in SourceBuffer.prototype),
    // The browser draws WebVTT only; ASS and PGS are converted or burned in.
    subtitleFormats: [],
  };
}

/** Height (in device pixels) worth sending to this screen when the server converts video. */
export function screenHeight(): number {
  const px = Math.max(window.screen.width, window.screen.height) * (window.devicePixelRatio || 1);
  // Landscape video on the long side: 1920 px wide → 1080 lines, 3840 → 2160.
  const lines = Math.round((px * 9) / 16);
  return [480, 720, 1080, 1440, 2160].find((h) => h >= lines * 0.9) ?? 2160;
}
