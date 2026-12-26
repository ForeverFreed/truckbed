import type { MediaFile, MediaStream } from "@truckbed/api-client";
import type { ReactNode } from "react";
import { useTranslation } from "react-i18next";
import {
  channelsLabel,
  codecName,
  containerName,
  formatBitrate,
  formatBytes,
  formatRuntime,
  hdrLabel,
  joinMeta,
  languageName,
  resolutionLabel,
} from "@/lib/format";
import { CopyValue } from "./CopyValue";
import { Disclosure } from "./Disclosure";
import { Facts } from "./Facts";
import { FormError } from "./Field";
import s from "./TechDetails.module.css";

/**
 * "Technical details" (DESIGN.md §7.4): collapsed by default; file, container, streams,
 * bitrate, path. Technical values are mono; the path is click-to-copy (§10).
 */
export function TechDetails({
  files,
  open,
  onOpenChange,
  actions,
}: {
  files: MediaFile[];
  open?: boolean;
  onOpenChange?: (open: boolean) => void;
  /** Shown under the files (§7.4: where the match came from, "Refresh metadata" and "Fix match…", for `manage_libraries`). */
  actions?: ReactNode;
}) {
  const { t } = useTranslation();
  if (files.length === 0 && !actions) return null;
  return (
    <Disclosure summary={t("tech.title")} open={open} onOpenChange={onOpenChange}>
      <div className={s.files}>
        {files.map((file) => (
          <FileDetails key={file.id} file={file} multiple={files.length > 1} />
        ))}
        {actions && <div className={s.actions}>{actions}</div>}
      </div>
    </Disclosure>
  );
}

function FileDetails({ file, multiple }: { file: MediaFile; multiple: boolean }) {
  const { t } = useTranslation();
  const flags = (x: { isDefault?: boolean; isForced: boolean; isHearingImpaired: boolean; isCommentary?: boolean }) => [
    x.isDefault && t("tech.default"),
    x.isForced && t("tech.forced"),
    x.isHearingImpaired && t("tech.sdh"),
    x.isCommentary && t("tech.commentary"),
  ];
  const video = file.streams.filter((x) => x.kind === "video");
  const audio = file.streams.filter((x) => x.kind === "audio");
  const subs = file.streams.filter((x) => x.kind === "subtitle");
  const videoLine = (v: MediaStream) =>
    joinMeta([
      resolutionLabel(v.width, v.height),
      v.profile ? t("tech.codecProfile", { codec: codecName(v.codec), profile: v.profile }) : codecName(v.codec),
      hdrLabel(v.hdr) || t("tech.sdr"),
      v.bitDepth ? t("tech.bitDepth", { depth: v.bitDepth }) : "",
      v.width && v.height ? t("tech.dimensions", { width: v.width, height: v.height }) : "",
      v.frameRate ? t("tech.frameRate", { fps: Math.round(v.frameRate * 100) / 100 }) : "",
      formatBitrate(v.bitrate),
    ]);
  const audioLine = (a: MediaStream) =>
    joinMeta([
      languageName(a.language),
      codecName(a.codec),
      channelsLabel(a),
      a.sampleRate ? t("tech.sampleRate", { khz: a.sampleRate / 1000 }) : "",
      formatBitrate(a.bitrate),
      a.title && a.title !== channelsLabel(a) ? a.title : "",
      ...flags(a),
    ]);
  return (
    <div className={s.file}>
      {multiple && <h3 className={s.fileName}>{file.fileName}</h3>}
      {file.probeError && <FormError>{t("tech.probeFailed")}</FormError>}
      <Facts stack>
        <dt>{t("tech.file")}</dt>
        <dd>
          <CopyValue value={file.path ?? file.fileName ?? ""} />
        </dd>
        <dt>{t("tech.container")}</dt>
        <dd className={s.mono}>
          {joinMeta([containerName(file.container), formatBytes(file.size), formatRuntime(file.durationMs), formatBitrate(file.bitrate)])}
        </dd>
        <dt>{t("tech.video")}</dt>
        <dd className={s.mono}>
          {video.length === 0 ? t("tech.none") : video.map((v) => <div key={v.index}>{videoLine(v)}</div>)}
        </dd>
        <dt>{t("tech.audio")}</dt>
        <dd className={s.mono}>
          {audio.length === 0 ? t("tech.none") : audio.map((a) => <div key={a.index}>{audioLine(a)}</div>)}
        </dd>
        <dt>{t("tech.subtitles")}</dt>
        <dd className={s.mono}>
          {subs.length === 0 && file.externalSubtitles.length === 0
            ? t("tech.none")
            : [
                ...subs.map((x) => (
                  <div key={`i${x.index}`}>
                    {joinMeta([languageName(x.language), codecName(x.codec), x.title ?? "", t("tech.embedded"), ...flags(x)])}
                  </div>
                )),
                ...file.externalSubtitles.map((x) => (
                  <div key={`e${x.id}`}>{joinMeta([languageName(x.language), codecName(x.codec), t("tech.external"), ...flags(x)])}</div>
                )),
              ]}
        </dd>
      </Facts>
    </div>
  );
}