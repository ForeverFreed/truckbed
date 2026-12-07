import type { MediaFile } from "@truckbed/api-client";
import { codecName, formatBytes, hdrLabel, joinMeta, resolutionLabel } from "./format";
import { detectCapabilities } from "@/platform/capabilities";

const videoOf = (f: MediaFile) => f.streams.find((s) => s.kind === "video");

/** One line describing a version: "4K · HEVC · HDR10 · 42 GB". */
export function versionLabel(f: MediaFile): string {
  const v = videoOf(f);
  return joinMeta([resolutionLabel(v?.width, v?.height), codecName(v?.codec), hdrLabel(v?.hdr), formatBytes(f.size)]) || (f.fileName ?? "");
}

/**
 * The version to play by default (DESIGN.md §7.2): the largest picture this client can play
 * without converting it (codec supported, and HDR only on an HDR display); otherwise the
 * largest. Files that failed to probe come last.
 */
export function bestVersion(files: MediaFile[]): MediaFile | undefined {
  if (files.length <= 1) return files[0];
  const caps = detectCapabilities();
  const score = (f: MediaFile) => {
    const v = videoOf(f);
    if (!v || f.probeError) return -1;
    const direct = Boolean(v.codec && caps.videoCodecs.includes(v.codec)) && (!v.hdr || caps.hdr);
    return (direct ? 1e9 : 0) + (v.height ?? 0) * 1e4 + (v.width ?? 0);
  };
  return [...files].sort((a, b) => score(b) - score(a))[0];
}
