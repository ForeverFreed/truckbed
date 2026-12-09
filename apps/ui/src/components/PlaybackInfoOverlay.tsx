import type { MediaFile, MediaStream, PlaybackInfo } from "@truckbed/api-client";
import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { codecName, containerName, formatBitrate, formatBytes, joinMeta } from "@/lib/format";
import { platform } from "@/platform";
import type { Player, PlayerLevel, PlayerStats } from "@/player";
import { modeText } from "@/player/labels";
import s from "./PlaybackInfoOverlay.module.css";

/** What the engine measures, and the seconds buffered ahead. */
function measure(player: Player): PlayerStats & { buffered: number } {
  return { buffered: Math.max(0, player.bufferedEnd - player.currentTime), ...player.stats() };
}

/**
 * The player's playback information overlay (`I`, DESIGN.md §8): how the stream plays and why,
 * the source, the engine and its decoder, the rendition playing, and the engine's measurements,
 * read once a second while it shows.
 */
export function PlaybackInfoOverlay(props: {
  player: Player;
  info: PlaybackInfo;
  file: Pick<MediaFile, "container" | "size">;
  videoStream: MediaStream | undefined;
  /** The engine's name (`Player.engine`). */
  engine: string;
  levels: readonly PlayerLevel[];
  /** The height playing now, where the engine says. */
  levelHeight: number | null;
  /** How fast the server converts the rendition playing, once it has measured it. */
  encoderSpeed: number | null | undefined;
}) {
  const { t } = useTranslation();
  const { player, info, file, videoStream, levelHeight } = props;
  const [stats, setStats] = useState(() => measure(player));
  useEffect(() => {
    const timer = window.setInterval(() => setStats(measure(player)), 1000);
    return () => window.clearInterval(timer);
  }, [player]);
  const playing = props.levels.find((l) => l.height === levelHeight);
  return (
    <aside className={s.playbackInfo} aria-label={t("player.playbackInfo")}>
      <h2>{t("player.playbackInfo")}</h2>
      <dl>
        <dt>{t("player.infoMode")}</dt>
        <dd>{modeText(info)}</dd>
        {info.reasons.length > 0 && (
          <>
            <dt>{t("player.infoWhy")}</dt>
            <dd>
              {info.reasons.map((r) => (
                <div key={r}>{t(`player.reason.${r}`)}</div>
              ))}
            </dd>
          </>
        )}
        <dt>{t("player.infoSource")}</dt>
        <dd>{joinMeta([containerName(file.container), videoStream && codecName(videoStream.codec), videoStream?.width && videoStream.height ? t("tech.dimensions", { width: videoStream.width, height: videoStream.height }) : null, file.size ? formatBytes(file.size) : null])}</dd>
        <dt>{t("player.infoPlayer")}</dt>
        <dd>{joinMeta([props.engine, platform.name !== "browser" && platform.name])}</dd>
        {stats.videoDecoder && (
          <>
            <dt>{t("player.infoDecoder")}</dt>
            <dd>
              {stats.videoDecoder.hardware === undefined
                ? stats.videoDecoder.name
                : t(stats.videoDecoder.hardware ? "player.infoDecoderHardware" : "player.infoDecoderSoftware", { name: stats.videoDecoder.name })}
            </dd>
          </>
        )}
        <dt>{t("player.infoPlaying")}</dt>
        <dd>{joinMeta([levelHeight ? t("player.qualityHeight", { height: levelHeight }) : null, playing && formatBitrate(playing.bitrate), info.encoder])}</dd>
        <dt>{t("player.infoBuffer")}</dt>
        <dd>{t("player.infoSeconds", { count: Math.round(stats.buffered) })}</dd>
        <dt>{t("player.infoFrames")}</dt>
        <dd>{t("player.infoDropped", { dropped: stats.dropped, decoded: stats.decoded })}</dd>
        {info.mode === "transcode" && typeof props.encoderSpeed === "number" && (
          <>
            <dt>{t("player.infoEncoderSpeed")}</dt>
            <dd>{t("activity.speed", { speed: props.encoderSpeed.toFixed(2) })}</dd>
          </>
        )}
      </dl>
    </aside>
  );
}
