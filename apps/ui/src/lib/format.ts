import type { MediaStream } from "@nitrate/api-client";

/** "1h 52m", "47m". */
export function formatRuntime(ms: number | null | undefined): string {
  if (!ms || ms <= 0) return "";
  const totalMin = Math.round(ms / 60000);
  if (totalMin < 1) return "<1m";
  const h = Math.floor(totalMin / 60);
  const m = totalMin % 60;
  if (h === 0) return `${m}m`;
  return m === 0 ? `${h}h` : `${h}h ${m}m`;
}

/** Clock style: "1:02:03", "4:05". */
export function formatClock(ms: number): string {
  const total = Math.max(0, Math.floor(ms / 1000));
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  const ss = String(s).padStart(2, "0");
  return h > 0 ? `${h}:${String(m).padStart(2, "0")}:${ss}` : `${m}:${ss}`;
}

export function formatBytes(bytes: number | null | undefined): string {
  if (bytes === null || bytes === undefined) return "";
  const units = ["B", "KB", "MB", "GB", "TB"];
  let v = bytes;
  let i = 0;
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024;
    i++;
  }
  return `${v >= 100 || i === 0 ? Math.round(v) : v.toFixed(1)} ${units[i]}`;
}

export function formatBitrate(bps: number | null | undefined): string {
  if (!bps) return "";
  if (bps >= 1_000_000) return `${(bps / 1_000_000).toFixed(1)} Mbps`;
  return `${Math.round(bps / 1000)} kbps`;
}

export function formatDateTime(ms: number | null | undefined): string {
  if (!ms) return "Never";
  return new Date(ms).toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" });
}

/** ffprobe reports ISO 639-2 codes ("eng", "ger"); map the common ones to BCP 47 for Intl. */
const ISO639_2: Record<string, string> = {
  eng: "en", spa: "es", fre: "fr", fra: "fr", ger: "de", deu: "de", ita: "it", por: "pt",
  jpn: "ja", kor: "ko", chi: "zh", zho: "zh", rus: "ru", dut: "nl", nld: "nl", swe: "sv",
  nor: "no", nob: "nb", dan: "da", fin: "fi", pol: "pl", tur: "tr", ara: "ar", hin: "hi",
  heb: "he", gre: "el", ell: "el", cze: "cs", ces: "cs", hun: "hu", tha: "th", ukr: "uk",
  vie: "vi", ind: "id", rum: "ro", ron: "ro",
};

let displayNames: Intl.DisplayNames | null | undefined;

export function languageName(code: string | null | undefined): string {
  if (!code || code === "und") return "Unknown";
  const tag = ISO639_2[code.toLowerCase()] ?? code;
  if (displayNames === undefined) {
    try {
      displayNames = new Intl.DisplayNames(undefined, { type: "language" });
    } catch {
      displayNames = null;
    }
  }
  try {
    return displayNames?.of(tag) ?? code;
  } catch {
    return code;
  }
}

const CODEC_NAMES: Record<string, string> = {
  h264: "H.264", hevc: "HEVC", h265: "HEVC", av1: "AV1", vp9: "VP9", vp8: "VP8",
  mpeg4: "MPEG-4", mpeg2video: "MPEG-2", aac: "AAC", ac3: "AC3", eac3: "E-AC3", dts: "DTS",
  truehd: "TrueHD", flac: "FLAC", opus: "Opus", vorbis: "Vorbis", mp3: "MP3",
  subrip: "SRT", srt: "SRT", ass: "ASS", ssa: "SSA", webvtt: "WebVTT", vtt: "WebVTT",
  hdmv_pgs_subtitle: "PGS", dvd_subtitle: "VobSub", mov_text: "MP4 text",
};

export function codecName(codec: string | null | undefined): string {
  if (!codec) return "Unknown";
  return CODEC_NAMES[codec.toLowerCase()] ?? codec.toUpperCase();
}

/** ffprobe format names ("matroska,webm", "mov,mp4,m4a,3gp,3g2,mj2") to what people call them. */
export function containerName(format: string | null | undefined): string {
  if (!format) return "";
  const f = format.toLowerCase();
  if (f.startsWith("matroska")) return "MKV";
  if (f.startsWith("mov,mp4")) return "MP4";
  if (f === "mpegts") return "MPEG-TS";
  return (f.split(",")[0] ?? f).toUpperCase();
}

export function channelsLabel(s: Pick<MediaStream, "channels" | "channelLayout">): string {
  switch (s.channels) {
    case 1:
      return "Mono";
    case 2:
      return "Stereo";
    case 6:
      return "5.1";
    case 8:
      return "7.1";
    case null:
    case undefined:
      return s.channelLayout ?? "";
    default:
      return `${s.channels} ch`;
  }
}

export function resolutionLabel(width: number | null | undefined, height: number | null | undefined): string {
  if (!width || !height) return "";
  if (width >= 3800 || height >= 2100) return "4K";
  if (width >= 2500 || height >= 1400) return "1440p";
  if (width >= 1900 || height >= 1000) return "1080p";
  if (width >= 1200 || height >= 700) return "720p";
  if (height >= 560) return "576p";
  if (height >= 470) return "480p";
  return `${height}p`;
}

export function hdrLabel(hdr: string | null | undefined): string {
  switch (hdr) {
    case "hdr10":
      return "HDR10";
    case "hlg":
      return "HLG";
    case "dolby_vision":
      return "Dolby Vision";
    default:
      return hdr ? hdr.toUpperCase() : "";
  }
}

/** "S1:E2", "S1:E2–E3". */
export function episodeLabel(season: number | null | undefined, ep: number | null | undefined, epEnd?: number | null): string {
  const parts: string[] = [];
  if (season !== null && season !== undefined) parts.push(`S${season}`);
  if (ep !== null && ep !== undefined) parts.push(epEnd ? `E${ep}–E${epEnd}` : `E${ep}`);
  return parts.join(":");
}

export function pluralize(n: number, one: string, many = `${one}s`): string {
  return `${n} ${n === 1 ? one : many}`;
}
