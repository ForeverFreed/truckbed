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
import { useEffect, useState, type ReactNode, type RefObject } from "react";
import { useTranslation } from "react-i18next";
import { formatClock } from "@/lib/format";
import { chapterAt, neighborChapterStartSec, type ChapterMarker } from "@/lib/playerMedia";
import { ChapterTicks } from "./ChapterTicks";
import { Button, IconButton } from "./Button";
import s from "./PlayerControls.module.css";
import { Delayed } from "./Skeleton";
import { Slider } from "./Slider";

/**
 * The player's own controls (DESIGN.md §8), themed like the rest of the UI. Everything is a
 * real button or a Radix slider, so mouse, touch, keyboard and a TV remote's D-pad all work.
 */

export const SKIP_SECONDS = 10;

type VideoSnapshot = {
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

const EMPTY: VideoSnapshot = { current: 0, mediaDuration: 0, buffered: 0, paused: true, loading: true, muted: false, volume: 1 };
const VIDEO_EVENTS = [
  "timeupdate",
  "progress",
  "play",
  "pause",
  "volumechange",
  "durationchange",
  "waiting",
  "playing",
  "seeking",
  "seeked",
  "canplay",
  "loadedmetadata",
  "loadstart",
  "emptied",
  "stalled",
  "error",
  "ended",
];

/**
 * Whether the video is waiting for picture. Before the first frame an autoplaying video is
 * still `paused` (it flips on start), so "starting" is: autoplay pending and not enough data.
 * A blocked autoplay (enough data, still paused) isn't loading: the Play button is the cue.
 */
function isLoading(video: HTMLVideoElement, started: boolean): boolean {
  if (video.error || video.ended) return false;
  if (video.seeking) return true;
  const short = video.readyState < HTMLMediaElement.HAVE_FUTURE_DATA;
  if (!video.paused) return short;
  return !started && video.autoplay && short;
}

function snapshot(video: HTMLVideoElement, started: boolean): VideoSnapshot {
  let buffered = 0;
  for (let i = 0; i < video.buffered.length; i++) {
    if (video.buffered.start(i) <= video.currentTime + 0.5) buffered = Math.max(buffered, video.buffered.end(i));
  }
  return {
    current: video.currentTime,
    mediaDuration: Number.isFinite(video.duration) && video.duration > 0 ? video.duration : 0,
    buffered,
    paused: video.paused,
    loading: isLoading(video, started),
    muted: video.muted || video.volume === 0,
    volume: video.volume,
  };
}

/** The video's state, refreshed on its own events, so the rest of the player doesn't re-render. */
function useVideoState(videoRef: RefObject<HTMLVideoElement | null>, knownDurationMs: number | null) {
  const [state, setState] = useState<VideoSnapshot>(EMPTY);
  useEffect(() => {
    const video = videoRef.current;
    if (!video) return;
    // Whether this source has played yet (a new source, e.g. a quality or track change,
    // starts over).
    let started = false;
    const update = (e?: Event) => {
      if (e?.type === "playing") started = true;
      else if (e?.type === "loadstart" || e?.type === "emptied") started = false;
      setState(snapshot(video, started));
    };
    update();
    for (const e of VIDEO_EVENTS) video.addEventListener(e, update);
    return () => {
      for (const e of VIDEO_EVENTS) video.removeEventListener(e, update);
    };
  }, [videoRef]);
  return { ...state, duration: state.mediaDuration || (knownDurationMs ?? 0) / 1000 };
}

function useFullscreen() {
  const [full, setFull] = useState(Boolean(document.fullscreenElement));
  useEffect(() => {
    const onChange = () => setFull(Boolean(document.fullscreenElement));
    document.addEventListener("fullscreenchange", onChange);
    return () => document.removeEventListener("fullscreenchange", onChange);
  }, []);
  return full;
}

// The element is the source of truth for playback state; these write to it, and its
// events flow back through `useVideoState`.
function seekVideo(video: HTMLVideoElement | null, sec: number) {
  if (video) video.currentTime = sec;
}

function setMuted(video: HTMLVideoElement | null, muted: boolean) {
  if (!video) return;
  if (!muted && video.volume === 0) video.volume = 1;
  video.muted = muted;
}

function setVolume(video: HTMLVideoElement | null, volume: number) {
  if (!video) return;
  video.volume = volume;
  video.muted = volume === 0;
}

export function toggleFullscreen(root: HTMLElement | null) {
  if (document.fullscreenElement) void document.exitFullscreen().catch(() => {});
  else void root?.requestFullscreen?.().catch(() => {});
}

/** Quick starts and short seeks don't flash a spinner (DESIGN.md loading rules). */
const LOADING_DELAY_MS = 300;

export function PlayerControls(props: {
  /** Faded out (idle while playing); focus inside brings them back. */
  hidden?: boolean;
  videoRef: RefObject<HTMLVideoElement | null>;
  rootRef: RefObject<HTMLDivElement | null>;
  durationMs: number | null;
  chapters: readonly ChapterMarker[];
  /** The subtitles menu (a `Menu` whose trigger is the subtitles button). */
  subtitlesMenu: (trigger: ReactNode) => ReactNode;
  /** Separate audio and quality menus (DESIGN.md §8). */
  audioMenu: (trigger: ReactNode) => ReactNode;
  qualityMenu: (trigger: ReactNode) => ReactNode;
  subtitlesOn: boolean;
  next?: { label: string; onPlay: () => void; highlight: boolean } | null;
}) {
  const { t } = useTranslation();
  const s0 = useVideoState(props.videoRef, props.durationMs);
  const full = useFullscreen();
  const [scrub, setScrub] = useState<number | null>(null);
  const shown = scrub ?? s0.current;

  const seekTo = (sec: number) => seekVideo(props.videoRef.current, Math.max(0, Math.min(sec, s0.duration || sec)));
  const toggle = () => {
    const video = props.videoRef.current;
    if (!video) return;
    if (video.paused) void video.play().catch(() => {});
    else video.pause();
  };

  // Busy state for assistive tech, on the player as a whole.
  useEffect(() => {
    const root = props.rootRef.current;
    if (!root) return;
    if (s0.loading) root.setAttribute("aria-busy", "true");
    else root.removeAttribute("aria-busy");
  }, [s0.loading, props.rootRef]);

  // While starting, the play/pause button shows the intent (playing), not `paused`.
  const showPlay = s0.paused && !s0.loading;

  return (
    <>
      {/* Outside the controls, so it stays visible while they fade out when idle. The live
          region is always there; its text appears with the spinner. */}
      <div className={s.loadingStatus} role="status" aria-live="polite">
        {s0.loading && (
          <Delayed ms={LOADING_DELAY_MS}>
            <div className={s.spinner}>
              <span className={s.ring} aria-hidden="true" />
              <span className={s.loadingText}>{t("player.loading")}</span>
            </div>
          </Delayed>
        )}
      </div>
    <div className={props.hidden ? `${s.controls} ${s.hidden}` : s.controls}>
      <Slider
        className={s.seek}
        size="lg"
        label={t("player.seek")}
        valueText={joinChapter(t("player.position", { time: formatClock(shown * 1000), total: formatClock(s0.duration * 1000) }), chapterAt(props.chapters, shown)?.title)}
        value={Math.min(shown, s0.duration || 0)}
        max={s0.duration || 1}
        step={1}
        trackOverlay={<ChapterTicks chapters={props.chapters} durationSec={s0.duration} />}
        buffered={s0.duration > 0 ? s0.buffered / s0.duration : 0}
        onValueChange={setScrub}
        onValueCommit={(v) => {
          seekTo(v);
          setScrub(null);
        }}
      />
      <div className={s.row}>
        <IconButton icon={showPlay ? Play : Pause} label={showPlay ? t("player.play") : t("player.pause")} onClick={toggle} variant="overlay" size="lg" data-player-primary="" />
        <IconButton icon={RotateCcw} label={t("player.back", { seconds: SKIP_SECONDS })} onClick={() => seekTo(s0.current - SKIP_SECONDS)} variant="overlay" size="lg" />
        <IconButton icon={RotateCw} label={t("player.forward", { seconds: SKIP_SECONDS })} onClick={() => seekTo(s0.current + SKIP_SECONDS)} variant="overlay" size="lg" />
        <span className={s.time}>
          {formatClock(shown * 1000)} <span className={s.total}>/ {formatClock(s0.duration * 1000)}</span>
        </span>
        <span className={s.spacer} />
        {props.next && (
          <Button variant={props.next.highlight ? "primary" : "ghost"} icon={SkipForward} onClick={props.next.onPlay} title={props.next.label} className={s.next}>
            {t("player.nextEpisode")}
          </Button>
        )}
        <div className={s.volume}>
          <IconButton
            icon={s0.muted ? VolumeX : Volume2}
            label={s0.muted ? t("player.unmute") : t("player.mute")}
            variant="overlay"
            size="lg"
            onClick={() => setMuted(props.videoRef.current, !s0.muted)}
          />
          <div className={s.volumeSlider}>
            <Slider
              label={t("player.volume")}
              valueText={`${Math.round((s0.muted ? 0 : s0.volume) * 100)}%`}
              value={s0.muted ? 0 : s0.volume}
              max={1}
              step={0.05}
              onValueChange={(v) => setVolume(props.videoRef.current, v)}
            />
          </div>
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
          onClick={() => toggleFullscreen(props.rootRef.current)}
        />
      </div>
    </div>
    </>
  );
}

/** What the player's shortcuts act on besides the video element. */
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

/** Seek position for screen readers, with the chapter title when the file has one. */
function joinChapter(position: string, chapter: string | null | undefined): string {
  return chapter ? `${position}, ${chapter}` : position;
}

/**
 * Keyboard shortcuts (DESIGN.md §8.1), unless a control that uses the key is focused:
 * Space/K (and OK/Enter with no control focused) play-pause, ←/→ 10 s, Shift+←/→ chapter (or 60 s), ↑/↓ volume, F full screen,
 * M mute, C subtitles cycle, A audio cycle, N next, 0–9 jump to 0–90 %.
 */
export function handlePlayerKey(e: KeyboardEvent, video: HTMLVideoElement | null, root: HTMLElement | null, actions: PlayerKeyActions): boolean {
  if (!video || e.ctrlKey || e.metaKey || e.altKey) return false;
  const target = e.target as HTMLElement | null;
  const tag = target?.tagName;
  const onButton = tag === "BUTTON" || tag === "A";
  const onSlider = target?.getAttribute("role") === "slider";
  const inMenu = Boolean(target?.closest("[role=menu]"));
  const key = e.key;
  if (inMenu || tag === "INPUT" || tag === "TEXTAREA" || target?.isContentEditable) return false;
  if (e.shiftKey && (key === "ArrowLeft" || key === "ArrowRight")) {
    const back = key === "ArrowLeft";
    const chapter = neighborChapterStartSec(actions.chapters, video.currentTime, back ? -1 : 1);
    const end = Number.isFinite(video.duration) ? video.duration : Infinity;
    video.currentTime = chapter ?? Math.min(end, Math.max(0, video.currentTime + (back ? -LONG_SKIP_SECONDS : LONG_SKIP_SECONDS)));
    return true;
  }
  if ((key === " " || key === "Enter") && onButton) return false;
  if (onSlider && key.startsWith("Arrow")) return false;
  if (key.length === 1 && key >= "0" && key <= "9" && !onSlider) {
    if (!Number.isFinite(video.duration) || video.duration <= 0) return false;
    video.currentTime = (video.duration * Number(key)) / 10;
    return true;
  }
  switch (key.length === 1 ? key.toLowerCase() : key) {
    case " ":
    case "Enter":
    case "k":
    case "MediaPlayPause":
      if (video.paused) void video.play().catch(() => {});
      else video.pause();
      return true;
    case "MediaPlay":
      void video.play().catch(() => {});
      return true;
    case "MediaPause":
      video.pause();
      return true;
    case "ArrowLeft":
    case "MediaRewind":
      // On a TV, Left/Right move between controls once one is focused.
      if (onButton && key === "ArrowLeft") return false;
      video.currentTime = Math.max(0, video.currentTime - SKIP_SECONDS);
      return true;
    case "ArrowRight":
    case "MediaFastForward":
      if (onButton && key === "ArrowRight") return false;
      video.currentTime = video.currentTime + SKIP_SECONDS;
      return true;
    case "ArrowUp":
      if (onButton) return false;
      video.muted = false;
      video.volume = Math.min(1, video.volume + 0.1);
      return true;
    case "ArrowDown":
      if (onButton) return false;
      video.volume = Math.max(0, video.volume - 0.1);
      return true;
    case "f":
      toggleFullscreen(root);
      return true;
    case "m":
      video.muted = !video.muted;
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
