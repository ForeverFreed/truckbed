import type { MediaFile, MediaStream } from "@nitrate/api-client";
import {
  channelsLabel,
  codecName,
  containerName,
  formatBitrate,
  formatBytes,
  formatRuntime,
  hdrLabel,
  languageName,
  resolutionLabel,
} from "../lib/format";

function flags(s: { isDefault?: boolean; isForced: boolean; isHearingImpaired: boolean }): string[] {
  const out: string[] = [];
  if (s.isDefault) out.push("Default");
  if (s.isForced) out.push("Forced");
  if (s.isHearingImpaired) out.push("SDH");
  return out;
}

function videoSummary(v: MediaStream): string {
  return [
    resolutionLabel(v.width, v.height),
    codecName(v.codec) + (v.profile ? ` ${v.profile}` : ""),
    hdrLabel(v.hdr) || "SDR",
    v.bitDepth ? `${v.bitDepth}-bit` : "",
    v.width && v.height ? `${v.width}×${v.height}` : "",
    v.frameRate ? `${Math.round(v.frameRate * 100) / 100} fps` : "",
    formatBitrate(v.bitrate),
  ]
    .filter(Boolean)
    .join(" · ");
}

function audioSummary(a: MediaStream): string {
  return [
    languageName(a.language),
    codecName(a.codec),
    channelsLabel(a),
    a.sampleRate ? `${a.sampleRate / 1000} kHz` : "",
    formatBitrate(a.bitrate),
    a.title && a.title !== channelsLabel(a) ? a.title : "",
    ...flags(a),
  ]
    .filter(Boolean)
    .join(" · ");
}

/** Technical details of an item's media files: video, audio tracks, subtitles. */
export function TechDetails({ files }: { files: MediaFile[] }) {
  if (files.length === 0) return null;
  return (
    <section className="tech" aria-labelledby="tech-title">
      <h2 id="tech-title">Technical details</h2>
      {files.map((file) => (
        <FileDetails key={file.id} file={file} multiple={files.length > 1} />
      ))}
    </section>
  );
}

function FileDetails({ file, multiple }: { file: MediaFile; multiple: boolean }) {
  const video = file.streams.filter((s) => s.kind === "video");
  const audio = file.streams.filter((s) => s.kind === "audio");
  const subs = file.streams.filter((s) => s.kind === "subtitle");
  return (
    <div className="tech-file">
      {multiple && <h3>{file.fileName}</h3>}
      {file.probeError && <p className="form-error">This file couldn't be analysed: {file.probeError}</p>}
      <dl className="facts">
        <dt>File</dt>
        <dd className="break">{file.path ?? file.fileName}</dd>
        <dt>Container</dt>
        <dd>
          {[containerName(file.container), formatBytes(file.size), formatRuntime(file.durationMs), formatBitrate(file.bitrate)]
            .filter(Boolean)
            .join(" · ")}
        </dd>
        <dt>Video</dt>
        <dd>
          {video.length === 0 ? (
            "None"
          ) : (
            <ul className="plain">
              {video.map((v) => (
                <li key={v.index}>{videoSummary(v)}</li>
              ))}
            </ul>
          )}
        </dd>
        <dt>Audio</dt>
        <dd>
          {audio.length === 0 ? (
            "None"
          ) : (
            <ul className="plain">
              {audio.map((a) => (
                <li key={a.index}>{audioSummary(a)}</li>
              ))}
            </ul>
          )}
        </dd>
        <dt>Subtitles</dt>
        <dd>
          {subs.length === 0 && file.externalSubtitles.length === 0 ? (
            "None"
          ) : (
            <ul className="plain">
              {subs.map((s) => (
                <li key={`i${s.index}`}>
                  {[languageName(s.language), codecName(s.codec), s.title ?? "", "Embedded", ...flags(s)]
                    .filter(Boolean)
                    .join(" · ")}
                </li>
              ))}
              {file.externalSubtitles.map((s) => (
                <li key={`e${s.id}`}>
                  {[languageName(s.language), codecName(s.codec), "External", ...flags(s)].filter(Boolean).join(" · ")}
                </li>
              ))}
            </ul>
          )}
        </dd>
      </dl>
    </div>
  );
}
