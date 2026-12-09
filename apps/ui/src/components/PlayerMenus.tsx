import type { MediaStream, PlaybackInfo, SubtitleTrack } from "@truckbed/api-client";
import type { Dispatch, ReactElement, ReactNode, SetStateAction } from "react";
import { useTranslation } from "react-i18next";
import { clampOffset, formatOffset, OFFSET_STEP_MS } from "@/lib/subtitleOffset";
import type { PlayerLevel } from "@/player";
import { offersCap, QUALITIES, type QualityId } from "@/player/decisions";
import { audioLabel, modeText, subtitleLabel } from "@/player/labels";
import { Menu, MenuItem, MenuLabel, MenuRadioGroup, MenuRadioItem, MenuSeparator } from "./Menu";
import s from "./PlayerMenus.module.css";

// The player's subtitles, audio and quality menus (DESIGN.md §8), each opened by its button in
// `PlayerControls`. They say what the viewer picks; the player screen decides what that changes.

type MenuProps = {
  /** The button that opens the menu. */
  trigger: ReactNode;
  onOpenChange: (open: boolean) => void;
};

/** Subtitles: off, each track, styled tracks drawn in with their original styling, and the timing under Advanced. */
export function SubtitlesMenu(props: MenuProps & {
  tracks: readonly SubtitleTrack[];
  /** The track showing (`null`: off), and whether it is drawn into the picture. */
  subtitle: string | null;
  burn: boolean;
  onSelect: (key: string | null, burn: boolean) => void;
  /** Whether the timing can change (a burned-in track, or an engine that shifts its own). */
  canTime: boolean;
  offsetMs: number;
  onOffsetChange: Dispatch<SetStateAction<number>>;
}) {
  const { t } = useTranslation();
  const { subtitle, offsetMs, onOffsetChange } = props;
  return (
    <Menu trigger={props.trigger as ReactElement} side="top" label={t("player.subtitles")} onOpenChange={props.onOpenChange}>
      <MenuLabel>{t("player.subtitles")}</MenuLabel>
      <MenuRadioGroup
        value={subtitle ? `${subtitle}|${props.burn ? "burn" : ""}` : "off"}
        onValueChange={(v) => {
          const [key, how] = v === "off" ? [null, ""] : (v.split("|") as [string, string]);
          props.onSelect(key, how === "burn");
        }}
      >
        <MenuRadioItem value="off">{t("player.off")}</MenuRadioItem>
        {props.tracks.map((x) => (
          <MenuRadioItem key={x.key} value={`${x.key}|`}>
            {subtitleLabel(x)}
          </MenuRadioItem>
        ))}
        {props.tracks
          .filter((x) => x.styled)
          .map((x) => (
            <MenuRadioItem key={`${x.key}-burn`} value={`${x.key}|burn`}>
              {t("player.originalStyling", { track: subtitleLabel(x) })}
            </MenuRadioItem>
          ))}
      </MenuRadioGroup>
      {props.canTime && (
        <>
          <MenuSeparator />
          <MenuLabel>{t("player.advanced")}</MenuLabel>
          <p className={s.mode} aria-live="polite">
            {t("player.subtitleTiming", { offset: formatOffset(offsetMs) })}
          </p>
          <MenuItem keepOpen disabled={!subtitle} onSelect={() => onOffsetChange((o) => clampOffset(o - OFFSET_STEP_MS))}>
            {t("player.subtitlesEarlier", { step: formatOffset(OFFSET_STEP_MS, false) })}
          </MenuItem>
          <MenuItem keepOpen disabled={!subtitle} onSelect={() => onOffsetChange((o) => clampOffset(o + OFFSET_STEP_MS))}>
            {t("player.subtitlesLater", { step: formatOffset(OFFSET_STEP_MS, false) })}
          </MenuItem>
          <MenuItem keepOpen disabled={offsetMs === 0} onSelect={() => onOffsetChange(0)}>
            {t("player.subtitleTimingReset")}
          </MenuItem>
        </>
      )}
    </Menu>
  );
}

/** Audio: the file's audio tracks. */
export function AudioMenu(props: MenuProps & { audios: readonly MediaStream[]; value: number | null; onSelect: (index: number) => void }) {
  const { t } = useTranslation();
  return (
    <Menu trigger={props.trigger as ReactElement} side="top" label={t("player.audio")} onOpenChange={props.onOpenChange}>
      <MenuLabel>{t("player.audio")}</MenuLabel>
      <MenuRadioGroup value={String(props.value ?? "")} onValueChange={(v) => props.onSelect(Number(v))}>
        {props.audios.map((a) => (
          <MenuRadioItem key={a.index} value={String(a.index)}>
            {audioLabel(a)}
          </MenuRadioItem>
        ))}
      </MenuRadioGroup>
    </Menu>
  );
}

/**
 * Quality: Auto and resolutions. With renditions to switch between (`ladder`) they are the
 * renditions, picked in place (`onLevel`); otherwise the fixed steps under the source's height,
 * each a new stream (`onRestart`). Under a session capped by a pick, Auto is a new stream too.
 */
export function QualityMenu(props: MenuProps & {
  ladder: readonly PlayerLevel[];
  /** The rendition picked (-1: Auto). */
  level: number;
  /** The cap the stream was started with. */
  quality: QualityId;
  /** The height playing now, where the engine says. */
  levelHeight: number | null;
  info: PlaybackInfo | null;
  sourceHeight: number | null | undefined;
  onLevel: (index: number) => void;
  onRestart: (quality: QualityId) => void;
}) {
  const { t } = useTranslation();
  const { ladder, quality, levelHeight, info } = props;
  return (
    <Menu trigger={props.trigger as ReactElement} side="top" label={t("player.quality")} onOpenChange={props.onOpenChange}>
      <MenuLabel>{t("player.quality")}</MenuLabel>
      <MenuRadioGroup
        value={ladder.length ? (props.level === -1 ? "auto" : String(props.level)) : quality}
        onValueChange={(v) => {
          if (v === "auto" && quality !== "auto") {
            // Under a resolution picked before there were renditions (or "Try a lower
            // quality"), the session itself is capped: Auto starts an uncapped one.
            props.onRestart("auto");
          } else if (ladder.length) {
            // Renditions share one timeline: switch without restarting the session.
            props.onLevel(v === "auto" ? -1 : Number(v));
          } else props.onRestart(v as QualityId);
        }}
      >
        <MenuRadioItem value="auto">
          {levelHeight
            ? t("player.qualityAutoAt", { height: levelHeight })
            : info && info.mode !== "transcode" && ladder.length === 0
              ? t("player.qualitySource")
              : t("player.qualityAuto")}
        </MenuRadioItem>
        {ladder.length
          ? [...ladder].reverse().map((q) => {
              const index = ladder.indexOf(q);
              return (
                <MenuRadioItem key={index} value={String(index)}>
                  {t("player.qualityHeight", { height: q.height })}
                </MenuRadioItem>
              );
            })
          : QUALITIES.flatMap(({ id, maxHeight }) =>
              maxHeight !== null && (id === quality || offersCap(maxHeight, props.sourceHeight))
                ? [
                    <MenuRadioItem key={id} value={id}>
                      {t("player.qualityHeight", { height: maxHeight })}
                    </MenuRadioItem>,
                  ]
                : [],
            )}
      </MenuRadioGroup>
      {info && (
        <>
          <MenuSeparator />
          <p className={s.mode}>{modeText(info)}</p>
        </>
      )}
    </Menu>
  );
}
