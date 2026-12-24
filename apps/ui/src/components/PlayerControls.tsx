import {
  AudioLines,
  Captions,
  Gauge,
  Maximize,
  Minimize,
  Pause,
  Play,
  RotateCcw,
  RotateCw,
  SkipForward,
  Volume2,
  VolumeX,
} from "lucide-react";
import { useEffect, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { i18n } from "@/i18n";
import { formatClock } from "@/lib/format";
import { chapterAt, neighborChapterStartSec, type ChapterMarker } from "@/lib/playerMedia";
import { platform } from "@/platform";
import type { Player } from "@/player";
import { ChapterTicks } from "./ChapterTicks";
import { Button, IconButton } from "./Button";
import s from "./PlayerControls.module.css";
import { Delayed } from "./Skeleton";
import { cx } from "@/lib/cx";
import shared from "@/styles/shared.module.css";
import { Slider } from "./Slider";

const SKIP_SECONDS = 10;

type PlayerSnapshot = {
  current: number;
  /** Seconds; 0 while unknown. */
  mediaDuration: number;
  buffered: number;
  paused: boolean;
  /** Waiting for picture: starting up, after a seek, or out of buffer while playing. */
  loading: boolean;
  muted: boolean;
  volume: number;
};

const EMPTY: PlayerSnapshot = { current: 0, mediaDuration: 0, buffered: 0, paused: true, loading: true, muted: false, volume: 1 };

const snapshot = (p: Player): PlayerSnapshot => ({
  current: p.currentTime,
  mediaDuration: p.duration,
  buffered: p.bufferedEnd,
  paused: p.paused,
  loading: p.loading,
  muted: p.muted || p.volume === 0,
  volume: p.volume,
});

/** The player's state, refreshed on its own events, so the rest of the player doesn't re-render. */
function usePlayerState(player: Player | null, knownDurationMs: number | null) {
  const [state, setState] = useState<PlayerSnapshot>(EMPTY);
  useEffect(() => {
    if (!player) return;
    const update = () => setState(snapshot(player));
    update();
    return player.on("state", update);
  }, [player]);
  return { ...state, duration: state.mediaDuration || (knownDurationMs ?? 0) / 1000 };
}

function useFullscreen() {
  const [full, setFull] = useState(() => platform.fullscreen.active());
  useEffect(() => platform.fullscreen.subscribe(() => setFull(platform.fullscreen.active())), []);
  return full;
}

// The player is the source of truth for playback state; these write to it, and its events
// flow back through `usePlayerState`.
function setMuted(player: Player | null, muted: boolean) {
  if (!player) return;
  if (!muted && player.volume === 0) player.setVolume(1);
  player.setMuted(muted);
}

function setVolume(player: Player | null, volume: number) {
  if (!player) return;
  player.setVolume(volume);
  player.setMuted(volume === 0);
}

export const togglePlay = (player: Player | null) => {
  if (player?.paused) player.play();
  else player?.pause();
};

/** Quick starts and short seeks don't flash a spinner (DESIGN.md §6.10). */
const LOADING_DELAY_MS = 300;

/**
 * The player's own controls (DESIGN.md §8), themed like the rest of the UI. Everything is a
 * real button or a Radix slider, so mouse, touch, keyboard and a TV remote's D-pad all work.
 */
export function PlayerControls(props: {
  /** Faded out (idle while playing); focus inside brings them back. */
  hidden?: boolean;
  player: Player | null;
  /** The player screen (full screen, the busy state). */
  root: HTMLElement | null;
  durationMs: number | null;
  chapters: readonly ChapterMarker[];
  /** The subtitles menu (a `Menu` whose trigger is the subtitles button). */
  subtitlesMenu: (trigger: ReactNode) => ReactNode;
  /** Separate audio and quality menus (DESIGN.md §8). */
  audioMenu: (trigger: ReactNode) => ReactNode;
  qualityMenu: (trigger: ReactNode) => ReactNode;
  subtitlesOn: boolean;
  /** What plays next: the series' next episode, or (`queue`) a playlist's next entry. */
  next?: { label: string; onPlay: () => void; highlight: boolean; queue?: boolean } | null;
  /** The connection is lost and the buffer is empty: which retry is running. */
  reconnecting?: { attempt: number; total: number } | null;
}) {
  const { t } = useTranslation();
  const s0 = usePlayerState(props.player, props.durationMs);
  const full = useFullscreen();
  const [scrub, setScrub] = useState<number | null>(null);
  // Where a finished scrub sent the player. The player's state only follows with its next
  // event, so until the seek has landed the bar stays here instead of flashing back.
  const [seekTarget, setSeekTarget] = useState<number | null>(null);
  const shown = scrub ?? seekTarget ?? s0.current;
  const { player } = props;
  useEffect(() => {
    if (!player || seekTarget === null) return;
    const landed = () => setSeekTarget(null);
    const offs = [player.on("seeked", landed), player.on("ended", landed), player.on("error", landed)];
    return () => offs.forEach((off) => off());
  }, [player, seekTarget]);

  const seekTo = (sec: number) => {
    props.player?.seek(Math.max(0, Math.min(sec, s0.duration || sec)));
  };
  const toggle = () => togglePlay(props.player);

  // Busy state for assistive tech, on the player as a whole.
  const { root } = props;
  useEffect(() => {
    if (!root) return;
    if (s0.loading) root.setAttribute("aria-busy", "true");
    else root.removeAttribute("aria-busy");
  }, [s0.loading, root]);

  // While starting, the play/pause button shows the intent (playing), not `paused`.
  const showPlay = s0.paused && !s0.loading;

  return (
    <>
      {/* Outside the controls, so it stays visible while they fade out when idle. The live
          region is always there; its text appears with the spinner. */}
      <div className={s.loadingStatus} role="status" aria-live="polite">
        {props.reconnecting ? (
          <div className={s.spinner}>
            <span className={cx(s.ring, s.ringRetry, shared.spin)} aria-hidden="true" />
            <span className={s.loadingText}>
              <strong>{t("player.reconnectingTitle")}</strong>
              <span>{t("player.reconnectingTry", props.reconnecting)}</span>
            </span>
          </div>
        ) : (
          s0.loading && (
            <Delayed ms={LOADING_DELAY_MS}>
              <div className={s.spinner}>
                <span className={cx(s.ring, shared.spin)} aria-hidden="true" />
                <span className={s.loadingText}>{t("player.loading")}</span>
              </div>
            </Delayed>
          )
        )}
      </div>
      <div className={cx(s.controls, props.hidden && s.hidden)}>
        <Slider
          className={s.seek}
          size="lg"
          label={t("player.seek")}
          valueText={joinChapter(t("player.position", { time: formatClock(shown * 1000), total: formatClock(s0.duration * 1000) }), chapterAt(props.chapters, shown)?.title)}
          value={Math.min(shown, s0.duration || 0)}
          max={s0.duration || 1}
          step={1}
          trackOverlay={<ChapterTicks chapters={props.chapters} durationSec={s0.duration} />}
          preview={s0.duration > 0 ? (v) => joinChapter(formatClock(v * 1000), chapterAt(props.chapters, v)?.title) : undefined}
          buffered={s0.duration > 0 ? s0.buffered / s0.duration : 0}
          onValueChange={setScrub}
          onValueCommit={(v) => {
            setSeekTarget(v);
            seekTo(v);
            setScrub(null);
          }}
          // A second is right for the pointer; the arrows do what they do everywhere here.
          onKeyDown={(e) => {
            if (props.player && handleArrow(e.nativeEvent, props.player, props.chapters)) e.preventDefault();
          }}
        />
        {/* One row; on phones two (the stylesheet): playing and Next, then the time and the options. */}
        <div className={s.row}>
          <div className={s.group}>
            <IconButton icon={showPlay ? Play : Pause} label={showPlay ? t("player.play") : t("player.pause")} onClick={toggle} variant="overlay" size="lg" data-player-primary="" />
            <IconButton icon={RotateCcw} label={t("player.back", { seconds: SKIP_SECONDS })} onClick={() => seekTo(s0.current - SKIP_SECONDS)} variant="overlay" size="lg" />
            <IconButton icon={RotateCw} label={t("player.forward", { seconds: SKIP_SECONDS })} onClick={() => seekTo(s0.current + SKIP_SECONDS)} variant="overlay" size="lg" />
          </div>
          <span className={s.time}>
            {formatClock(shown * 1000)} <span className={s.total}>/ {formatClock(s0.duration * 1000)}</span>
          </span>
          <span className={s.spacer} />
          {props.next && (
            <Button variant={props.next.highlight ? "primary" : "ghost"} icon={SkipForward} onClick={props.next.onPlay} title={props.next.label} className={s.next}>
              {props.next.queue ? t("player.nextInQueue") : t("player.nextEpisode")}
            </Button>
          )}
          <span className={s.break} />
          <div className={cx(s.group, s.options)}>
            <div className={s.volume}>
              <div className={s.volumeSlider}>
                <Slider
                  label={t("player.volume")}
                  valueText={t("player.volumePercent", { percent: Math.round((s0.muted ? 0 : s0.volume) * 100) })}
                  value={s0.muted ? 0 : s0.volume}
                  max={1}
                  step={0.05}
                  onValueChange={(v) => setVolume(props.player, v)}
                />
              </div>
              <IconButton
                icon={s0.muted ? VolumeX : Volume2}
                label={s0.muted ? t("player.unmute") : t("player.mute")}
                variant="overlay"
                size="lg"
                onClick={() => setMuted(props.player, !s0.muted)}
              />
            </div>
            {props.subtitlesMenu(
              <IconButton icon={Captions} label={t("player.subtitles")} variant="overlay" size="lg" pressed={props.subtitlesOn} data-subtitles="" />,
            )}
            {props.audioMenu(<IconButton icon={AudioLines} label={t("player.audio")} variant="overlay" size="lg" data-audio="" />)}
            {props.qualityMenu(<IconButton icon={Gauge} label={t("player.quality")} variant="overlay" size="lg" />)}
            <IconButton
              icon={full ? Minimize : Maximize}
              label={full ? t("player.exitFullscreen") : t("player.fullscreen")}
              variant="overlay"
              size="lg"
              onClick={() => platform.fullscreen.toggle(props.root)}
            />
          </div>
        </div>
      </div>
    </>
  );
}

/** What the player's shortcuts act on besides the player itself. */
export type PlayerKeyActions = {
  /** `C`: cycle subtitles (off → each track → off). */
  cycleSubtitles: () => void;
  /** `A`: cycle audio tracks. */
  cycleAudio: () => void;
  /** `N`: next episode, if any. */
  next: () => void;
  /** `Shift+←/→` jump between these, or ±60 s without chapters. */
  chapters: readonly ChapterMarker[];
};

const LONG_SKIP_SECONDS = 60;
/** What `↑`/`↓` change the volume by. */
const VOLUME_STEP = 0.1;

/** The volume one step up or down, kept to whole percents so ten steps down reach 0 exactly. */
function stepVolume(volume: number, step: number): number {
  return Math.min(1, Math.max(0, Math.round((volume + step) * 100) / 100));
}

/** Seek position for screen readers, with the chapter title when the file has one. */
function joinChapter(position: string, chapter: string | null | undefined): string {
  return chapter ? i18n.t("player.positionInChapter", { position, chapter }) : position;
}

/** The arrow keys: ←/→ 10 s, Shift+←/→ chapter (or 60 s), ↑/↓ volume. */
function handleArrow(e: KeyboardEvent, player: Player, chapters: readonly ChapterMarker[]): boolean {
  if (e.ctrlKey || e.metaKey || e.altKey) return false;
  if (e.key === "ArrowUp" || e.key === "ArrowDown") {
    setVolume(player, stepVolume(player.volume, e.key === "ArrowUp" ? VOLUME_STEP : -VOLUME_STEP));
    return true;
  }
  if (e.key !== "ArrowLeft" && e.key !== "ArrowRight") return false;
  const way = e.key === "ArrowLeft" ? -1 : 1;
  const chapter = e.shiftKey ? neighborChapterStartSec(chapters, player.currentTime, way) : null;
  const end = player.duration || Infinity;
  player.seek(chapter ?? Math.min(end, Math.max(0, player.currentTime + way * (e.shiftKey ? LONG_SKIP_SECONDS : SKIP_SECONDS))));
  return true;
}

/**
 * Keyboard shortcuts (DESIGN.md §8.1), unless a control that uses the key is focused:
 * Space/K (and OK/Enter with no control focused) play-pause, ←/→ 10 s, Shift+←/→ chapter (or 60 s), ↑/↓ volume, F full screen,
 * M mute, C subtitles cycle, A audio cycle, N next, 0–9 jump to 0–90 %.
 */
export function handlePlayerKey(e: KeyboardEvent, player: Player | null, root: HTMLElement | null, actions: PlayerKeyActions): boolean {
  if (!player || e.ctrlKey || e.metaKey || e.altKey) return false;
  const target = e.target as HTMLElement | null;
  const tag = target?.tagName;
  const onButton = tag === "BUTTON" || tag === "A";
  const onSlider = target?.getAttribute("role") === "slider";
  const inMenu = Boolean(target?.closest("[role=menu]"));
  const key = e.key;
  if (inMenu || tag === "INPUT" || tag === "TEXTAREA" || target?.isContentEditable) return false;
  if (key.startsWith("Arrow")) {
    // On a control, arrows are its own (a slider's) or move between controls (a remote's);
    // jumping a chapter works from anywhere.
    if ((onButton || onSlider) && !(e.shiftKey && (key === "ArrowLeft" || key === "ArrowRight"))) return false;
    return handleArrow(e, player, actions.chapters);
  }
  if ((key === " " || key === "Enter") && onButton) return false;
  if (key.length === 1 && key >= "0" && key <= "9" && !onSlider) {
    if (player.duration <= 0) return false;
    player.seek((player.duration * Number(key)) / 10);
    return true;
  }
  switch (key.length === 1 ? key.toLowerCase() : key) {
    case " ":
    case "Enter":
    case "k":
    case "MediaPlayPause":
      togglePlay(player);
      return true;
    case "MediaPlay":
      player.play();
      return true;
    case "MediaPause":
      player.pause();
      return true;
    case "MediaRewind":
      player.seek(Math.max(0, player.currentTime - SKIP_SECONDS));
      return true;
    case "MediaFastForward":
      player.seek(player.currentTime + SKIP_SECONDS);
      return true;
    case "f":
      platform.fullscreen.toggle(root);
      return true;
    case "m":
      setMuted(player, !(player.muted || player.volume === 0));
      return true;
    case "c":
      actions.cycleSubtitles();
      return true;
    case "a":
      actions.cycleAudio();
      return true;
    case "n":
    case "MediaTrackNext":
      actions.next();
      return true;
    default:
      return false;
  }
}
