import type { ClientCapabilities } from "@nitrate/api-client";

/**
 * What this browser can play, asked from the browser itself, so the server only converts
 * what's needed. Codec strings are probed with Media Source Extensions (what hls.js plays
 * through), or with the video element where MSE is missing (native HLS, e.g. Safari/iOS).
 */
export function detectCapabilities(): ClientCapabilities {
  const video = document.createElement("video");
  const MSE = (window as { MediaSource?: typeof MediaSource }).MediaSource;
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
  };
}

/**
 * Play HLS with the browser's own player instead of hls.js: only without Media Source
 * Extensions (older iPhones). Recent Chromium answers "maybe" for HLS but doesn't play fMP4
 * playlists reliably, and hls.js behaves the same everywhere.
 */
export function prefersNativeHls(): boolean {
  const w = window as { MediaSource?: unknown; ManagedMediaSource?: unknown };
  if (w.MediaSource || w.ManagedMediaSource) return false;
  return document.createElement("video").canPlayType("application/vnd.apple.mpegurl") !== "";
}
/** Height (in device pixels) worth sending to this screen when the server converts video. */
export function screenHeight(): number {
  const px = Math.max(window.screen.width, window.screen.height) * (window.devicePixelRatio || 1);
  // Landscape video on the long side: 1920 px wide → 1080 lines, 3840 → 2160.
  const lines = Math.round((px * 9) / 16);
  return [480, 720, 1080, 1440, 2160].find((h) => h >= lines * 0.9) ?? 2160;
}