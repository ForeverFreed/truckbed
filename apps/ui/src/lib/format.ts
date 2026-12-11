import type { MediaStream, Resolution } from "@truckbed/api-client";
import { i18n } from "@/i18n";
import { intlLanguageTag } from "./languages";

/**
 * Display formatting (DESIGN.md §7.2, §14, §15): `Intl` with the UI's locale, digits for
 * numbers, a space before units. Missing values give "" so callers can drop them from " · "
 * lists (never "N/A" or "0 min").
 */

const locale = () => i18n.language || "en";

/**
 * One `Intl` formatter per locale and options, made on first use: grids format per card, and
 * building a formatter costs far more than using one.
 */
function cached<O, F>(make: (locale: string, options: O | undefined) => F): (options?: O) => F {
  const made = new Map<string, F>();
  return (options) => {
    const key = `${locale()} ${JSON.stringify(options ?? {})}`;
    let f = made.get(key);
    if (!f) {
      f = make(locale(), options);
      made.set(key, f);
    }
    return f;
  };
}
const numberFormat = cached((l, o?: Intl.NumberFormatOptions) => new Intl.NumberFormat(l, o));
const dateTimeFormat = cached((l, o?: Intl.DateTimeFormatOptions) => new Intl.DateTimeFormat(l, o));
const relativeTimeFormat = cached((l, o?: Intl.RelativeTimeFormatOptions) => new Intl.RelativeTimeFormat(l, o));

/** "1h 52m", "48m", "2h". */
export function formatRuntime(ms: number | null | undefined): string {
  if (!ms || ms <= 0) return "";
  const totalMin = Math.max(1, Math.round(ms / 60000));
  const h = Math.floor(totalMin / 60);
  const m = totalMin % 60;
  if (h === 0) return i18n.t("format.minutes", { m });
  return m === 0 ? i18n.t("format.hours", { h }) : i18n.t("format.hoursMinutes", { h, m });
}

/** "32m left". */
export function formatRemaining(ms: number | null | undefined): string {
  const runtime = formatRuntime(ms);
  return runtime ? i18n.t("format.left", { time: runtime }) : "";
}

/** Clock style for the player: "1:02:03", "4:05". */
export function formatClock(ms: number): string {
  const total = Math.max(0, Math.floor(ms / 1000));
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  const ss = String(s).padStart(2, "0");
  return h > 0 ? `${h}:${String(m).padStart(2, "0")}:${ss}` : `${m}:${ss}`;
}

/** "4.2 GB" (binary multiples, labelled the common way). */
export function formatBytes(bytes: number | null | undefined): string {
  if (bytes === null || bytes === undefined) return "";
  const units = ["B", "KB", "MB", "GB", "TB"];
  let v = bytes;
  let i = 0;
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024;
    i++;
  }
  const n = numberFormat({ maximumFractionDigits: v >= 100 || i === 0 ? 0 : 1 }).format(v);
  return `${n} ${units[i]}`;
}

/** "12 Mbps", "640 kbps". */
export function formatBitrate(bps: number | null | undefined): string {
  if (!bps) return "";
  const nf = (v: number, digits: number) => numberFormat({ maximumFractionDigits: digits }).format(v);
  if (bps >= 1_000_000) return `${nf(bps / 1_000_000, 1)} Mbps`;
  return `${nf(bps / 1000, 0)} kbps`;
}

/** "14:05", or with the date ("Mar 3, 14:05") for moments further back than a day. */
export function formatTime(ms: number, withDate: boolean): string {
  const options: Intl.DateTimeFormatOptions = withDate ? { month: "short", day: "numeric", hour: "numeric", minute: "2-digit" } : { hour: "numeric", minute: "2-digit" };
  return dateTimeFormat(options).format(ms);
}

/** "12%", from a percentage (0–100). */
export function formatPercent(percent: number): string {
  return numberFormat({ style: "percent", maximumFractionDigits: percent < 10 ? 1 : 0 }).format(percent / 100);
}

/** A rate in bytes per second as bits: "12 Mbps", "640 kbps", "200 bps". */
export function formatRate(bytesPerSecond: number): string {
  const bps = bytesPerSecond * 8;
  if (bps >= 1000) return formatBitrate(bps);
  return `${numberFormat({ maximumFractionDigits: 0 }).format(bps)} bps`;
}

export function formatNumber(n: number): string {
  return numberFormat().format(n);
}

const DAY = 86_400_000;

/**
 * Relative for the last week ("2 hours ago", "yesterday"), absolute after that ("Mar 3", with
 * the year when it isn't this year). DESIGN.md §14.
 */
export function formatDate(ms: number | null | undefined, now = Date.now()): string {
  if (!ms) return "";
  const diff = ms - now;
  if (Math.abs(diff) < 7 * DAY) {
    const rtf = relativeTimeFormat({ numeric: "auto" });
    const abs = Math.abs(diff);
    if (abs < 60_000) return rtf.format(0, "second");
    if (abs < 3_600_000) return rtf.format(Math.round(diff / 60_000), "minute");
    if (abs < DAY) return rtf.format(Math.round(diff / 3_600_000), "hour");
    return rtf.format(Math.round(diff / DAY), "day");
  }
  const d = new Date(ms);
  const sameYear = d.getFullYear() === new Date(now).getFullYear();
  return dateTimeFormat({
    month: "short",
    day: "numeric",
    ...(sameYear ? {} : { year: "numeric" }),
  }).format(d);
}

/** A calendar date from the API ("2019-07-26") in the UI locale, without time-zone shifts. */
export function formatCalendarDate(iso: string | null | undefined): string {
  if (!iso) return "";
  const [y, m, d] = iso.split("-").map(Number);
  if (!y || !m || !d) return iso;
  return dateTimeFormat({ year: "numeric", month: "short", day: "numeric", timeZone: "UTC" }).format(
    Date.UTC(y, m - 1, d),
  );
}

let displayNames: { lang: string; names: Intl.DisplayNames | null } | undefined;

/** "English", "Deutsch" → in the UI language. Unknown codes: "Unknown language". */
export function languageName(code: string | null | undefined): string {
  if (!code || code === "und") return i18n.t("format.unknownLanguage");
  // ffprobe reports ISO 639-2 codes ("eng", "ger"); Intl takes their two-letter form.
  const tag = intlLanguageTag(code);
  if (displayNames?.lang !== locale()) {
    let names: Intl.DisplayNames | null = null;
    try {
      names = new Intl.DisplayNames(locale(), { type: "language" });
    } catch {
      // Intl.DisplayNames exists from Chromium 81; keep the code if it's missing.
    }
    displayNames = { lang: locale(), names };
  }
  try {
    return displayNames.names?.of(tag) ?? code;
  } catch {
    return code;
  }
}

const CODEC_NAMES: Record<string, string> = {
  h264: "H.264", hevc: "HEVC", h265: "HEVC", av1: "AV1", vp9: "VP9", vp8: "VP8",
  mpeg4: "MPEG-4", mpeg2video: "MPEG-2", vc1: "VC-1", aac: "AAC", ac3: "AC3", eac3: "E-AC3", dts: "DTS",
  truehd: "TrueHD", flac: "FLAC", opus: "Opus", vorbis: "Vorbis", mp3: "MP3",
  subrip: "SRT", srt: "SRT", ass: "ASS", ssa: "SSA", webvtt: "WebVTT", vtt: "WebVTT",
  hdmv_pgs_subtitle: "PGS", dvd_subtitle: "VobSub", mov_text: "MP4 text",
};

/** Technical names are the same in every language. */
export function codecName(codec: string | null | undefined): string {
  if (!codec) return "";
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
      return i18n.t("format.mono");
    case 2:
      return i18n.t("format.stereo");
    case 6:
      return "5.1";
    case 8:
      return "7.1";
    case null:
    case undefined:
      return s.channelLayout ?? "";
    default:
      return i18n.t("format.channels", { count: s.channels });
  }
}

export function resolutionLabel(width: number | null | undefined, height: number | null | undefined): string {
  if (!width || !height) return "";
  if (width >= 3800 || height >= 2100) return i18n.t("format.res4k");
  const p = (h: number) => i18n.t("format.resHeight", { height: h });
  if (width >= 2500 || height >= 1400) return p(1440);
  if (width >= 1900 || height >= 1000) return p(1080);
  if (width >= 1200 || height >= 700) return p(720);
  if (height >= 560) return p(576);
  if (height >= 470) return p(480);
  return p(height);
}

/** A library's resolution class (a filter chip, a list column): 4K, 1080p, 720p or SD. */
export function resolutionName(r: Resolution): string {
  switch (r) {
    case "uhd":
      return i18n.t("format.res4k");
    case "fhd":
      return i18n.t("format.resHeight", { height: 1080 });
    case "hd":
      return i18n.t("format.resHeight", { height: 720 });
    case "sd":
      return i18n.t("format.resSd");
  }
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

/** "S1 · E4", "S1 · E4–E5", "E4" (DESIGN.md §7.2). */
export function episodeLabel(season: number | null | undefined, ep: number | null | undefined, epEnd?: number | null): string {
  const parts: string[] = [];
  if (season !== null && season !== undefined) parts.push(i18n.t("format.season", { n: season }));
  if (ep !== null && ep !== undefined)
    parts.push(epEnd ? i18n.t("format.episodeRange", { n: ep, end: epEnd }) : i18n.t("format.episode", { n: ep }));
  return parts.join(" · ");
}

/** Joins the present parts with " · ", dropping empty ones (no dangling separators). */
export function joinMeta(parts: (string | number | null | undefined | false)[]): string {
  return parts.filter((p) => p !== null && p !== undefined && p !== false && p !== "").join(" · ");
}
