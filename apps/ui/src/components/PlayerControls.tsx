import { useEffect, useState, type CSSProperties, type ReactNode, type RefObject } from "react";
import { formatClock } from "../lib/format";

/**
 * The player's own controls, themed like the rest of the UI (the browser's built-in controls
 * look different everywhere and can't hold our menus). Everything is a real button or a
 * range input, so it works with a mouse, touch, a keyboard and a TV remote's D-pad.
 */

const SKIP_SECONDS = 10;

/** Inline SVG icons (no icon font: nothing extra to download). */
function Icon({ name }: { name: IconName }) {
  return (
    <svg className="icon" viewBox="0 0 24 24" aria-hidden="true" focusable="false">
      <path d={ICONS[name]} />
    </svg>
  );
}

const ICONS = {
  play: "M8 5.14v13.72a1 1 0 0 0 1.5.86l11-6.86a1 1 0 0 0 0-1.72l-11-6.86A1 1 0 0 0 8 5.14Z",
  pause: "M7 5h3.5v14H7zM13.5 5H17v14h-3.5z",
  back: "M12.5 3a9 9 0 1 1-8.94 10h2.02a7 7 0 1 0 1.8-5.6L10 10H3V3l2.95 2.95A8.97 8.97 0 0 1 12.5 3Z",
  forward: "M11.5 3a9 9 0 1 0 8.94 10h-2.02a7 7 0 1 1-1.8-5.6L14 10h7V3l-2.95 2.95A8.97 8.97 0 0 0 11.5 3Z",
  volume: "M4 9v6h4l5 4V5L8 9H4Zm12.5 3a4.5 4.5 0 0 0-2.5-4.03v8.06A4.5 4.5 0 0 0 16.5 12ZM14 3.23v2.06a7 7 0 0 1 0 13.42v2.06a9 9 0 0 0 0-17.54Z",
  muted: "M4 9v6h4l5 4V5L8 9H4Zm12.6-.4L15.2 10l2 2-2 2 1.4 1.4 2-2 2 2 1.4-1.4-2-2 2-2-1.4-1.4-2 2-2-2Z",
  subtitles: "M4 5h16a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V7a2 2 0 0 1 2-2Zm1 9v2h8v-2H5Zm10 0v2h4v-2h-4Zm-10-4v2h4v-2H5Zm6 0v2h8v-2h-8Z",
  settings:
    "M19.14 12.94a7.3 7.3 0 0 0 0-1.88l2.03-1.58a.5.5 0 0 0 .12-.64l-1.92-3.32a.5.5 0 0 0-.6-.22l-2.39.96a7 7 0 0 0-1.63-.94l-.36-2.54a.5.5 0 0 0-.5-.42h-3.84a.5.5 0 0 0-.5.42l-.36 2.54a7 7 0 0 0-1.63.94l-2.39-.96a.5.5 0 0 0-.6.22L2.65 8.84a.5.5 0 0 0 .12.64l2.03 1.58a7.3 7.3 0 0 0 0 1.88l-2.03 1.58a.5.5 0 0 0-.12.64l1.92 3.32a.5.5 0 0 0 .6.22l2.39-.96c.5.38 1.05.7 1.63.94l.36 2.54a.5.5 0 0 0 .5.42h3.84a.5.5 0 0 0 .5-.42l.36-2.54a7 7 0 0 0 1.63-.94l2.39.96a.5.5 0 0 0 .6-.22l1.92-3.32a.5.5 0 0 0-.12-.64l-2.03-1.58ZM12 15.5a3.5 3.5 0 1 1 0-7 3.5 3.5 0 0 1 0 7Z",
  fullscreen: "M5 5h5V3H3v7h2V5Zm9-2v2h5v5h2V3h-7Zm5 16h-5v2h7v-7h-2v5ZM5 14H3v7h7v-2H5v-5Z",
  exitFullscreen: "M8 8H3v2h7V3H8v5Zm8-5h-2v7h7V8h-5V3ZM3 16h5v5h2v-7H3v2Zm11 5h2v-5h5v-2h-7v7Z",
  next: "M6 6.5v11a1 1 0 0 0 1.55.83L15 13.2V17h2V7h-2v3.8L7.55 5.67A1 1 0 0 0 6 6.5Z",
} as const;
type IconName = keyof typeof ICONS;

export type MenuSection = "subtitles" | "settings";

/** Re-renders on the video's own events, so the rest of the player doesn't. */
function useVideoState(videoRef: RefObject<HTMLVideoElement | null>, knownDurationMs: number | null) {
  const [, setTick] = useState(0);
  useEffect(() => {
    const video = videoRef.current;
    if (!video) return;
    const bump = () => setTick((n) => n + 1);
    const events = ["timeupdate", "progress", "play", "pause", "volumechange", "durationchange", "waiting", "playing", "seeking", "seeked", "canplay", "loadedmetadata"];
    for (const e of events) video.addEventListener(e, bump);
    return () => {
      for (const e of events) video.removeEventListener(e, bump);
    };
  }, [videoRef]);
  const video = videoRef.current;
  const duration =
    video && Number.isFinite(video.duration) && video.duration > 0 ? video.duration : (knownDurationMs ?? 0) / 1000;
  let buffered = 0;
  if (video) {
    for (let i = 0; i < video.buffered.length; i++) {
      if (video.buffered.start(i) <= video.currentTime + 0.5) buffered = Math.max(buffered, video.buffered.end(i));
    }
  }
  return {
    video,
    current: video?.currentTime ?? 0,
    duration,
    buffered,
    paused: video?.paused ?? true,
    // Waiting for data while meant to be playing (or seeking).
    stalled: Boolean(video && !video.paused && video.readyState < 3) || Boolean(video?.seeking),
    muted: video ? video.muted || video.volume === 0 : false,
    volume: video?.volume ?? 1,
  };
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

export function toggleFullscreen(root: HTMLElement | null) {
  if (document.fullscreenElement) void document.exitFullscreen().catch(() => {});
  else void root?.requestFullscreen?.().catch(() => {});
}

export function PlayerControls(props: {
  videoRef: RefObject<HTMLVideoElement | null>;
  rootRef: RefObject<HTMLDivElement | null>;
  durationMs: number | null;
  subtitlesOn: boolean;
  menu: MenuSection | null;
  onMenu: (section: MenuSection | null) => void;
  next?: { label: string; onPlay: () => void; highlight: boolean } | null;
  hasMenus: boolean;
}) {
  const { videoRef, menu } = props;
  const s = useVideoState(videoRef, props.durationMs);
  const full = useFullscreen();
  const [scrub, setScrub] = useState<number | null>(null);
  const shown = scrub ?? s.current;
  const pct = (x: number) => (s.duration > 0 ? Math.min(100, (x / s.duration) * 100) : 0);

  const seekTo = (t: number) => {
    if (s.video) s.video.currentTime = Math.max(0, Math.min(t, s.duration || t));
  };
  const toggle = () => {
    if (!s.video) return;
    if (s.video.paused) void s.video.play().catch(() => {});
    else s.video.pause();
  };

  return (
    <div className="player-controls">
      {s.stalled && (
        <div className="player-spinner" aria-hidden="true">
          <span />
        </div>
      )}
      <div className="seek">
        <input
          type="range"
          className="seek-range"
          aria-label="Seek"
          aria-valuetext={`${formatClock(shown * 1000)} of ${formatClock(s.duration * 1000)}`}
          min={0}
          max={s.duration || 1}
          step="any"
          value={Math.min(shown, s.duration || 1)}
          style={{ "--played": `${pct(shown)}%`, "--buffered": `${pct(s.buffered)}%` } as CSSProperties}
          onChange={(e) => setScrub(Number(e.target.value))}
          onPointerUp={() => {
            if (scrub !== null) seekTo(scrub);
            setScrub(null);
          }}
          onKeyUp={() => {
            if (scrub !== null) seekTo(scrub);
            setScrub(null);
          }}
          onBlur={() => setScrub(null)}
        />
      </div>
      <div className="controls-row">
        <ControlButton label={s.paused ? "Play" : "Pause"} onClick={toggle} icon={s.paused ? "play" : "pause"} primary />
        <ControlButton label={`Back ${SKIP_SECONDS} seconds`} onClick={() => seekTo(s.current - SKIP_SECONDS)} icon="back" />
        <ControlButton label={`Forward ${SKIP_SECONDS} seconds`} onClick={() => seekTo(s.current + SKIP_SECONDS)} icon="forward" />
        <div className="volume">
          <ControlButton
            label={s.muted ? "Unmute" : "Mute"}
            icon={s.muted ? "muted" : "volume"}
            onClick={() => {
              if (!s.video) return;
              if (s.muted && s.video.volume === 0) s.video.volume = 1;
              s.video.muted = !s.muted;
            }}
          />
          <input
            type="range"
            className="volume-range"
            aria-label="Volume"
            min={0}
            max={1}
            step={0.05}
            value={s.muted ? 0 : s.volume}
            style={{ "--played": `${(s.muted ? 0 : s.volume) * 100}%` } as CSSProperties}
            onChange={(e) => {
              if (!s.video) return;
              s.video.volume = Number(e.target.value);
              s.video.muted = Number(e.target.value) === 0;
            }}
          />
        </div>
        <span className="time" aria-hidden="true">
          {formatClock(shown * 1000)} <span className="muted">/ {formatClock(s.duration * 1000)}</span>
        </span>
        <span className="controls-spacer" />
        {props.next && (
          <button
            type="button"
            className={props.next.highlight ? "control-btn control-next highlight" : "control-btn control-next"}
            onClick={props.next.onPlay}
            title={props.next.label}
          >
            <Icon name="next" />
            <span className="control-label">Next episode</span>
            <span className="sr-only"> {props.next.label}</span>
          </button>
        )}
        {props.hasMenus && (
          <>
            <ControlButton
              label="Subtitles"
              icon="subtitles"
              pressed={menu === "subtitles"}
              active={props.subtitlesOn}
              controls="player-menu"
              onClick={() => props.onMenu(menu === "subtitles" ? null : "subtitles")}
            />
            <ControlButton
              label="Audio and quality"
              icon="settings"
              pressed={menu === "settings"}
              controls="player-menu"
              onClick={() => props.onMenu(menu === "settings" ? null : "settings")}
            />
          </>
        )}
        <ControlButton
          label={full ? "Exit full screen" : "Full screen"}
          icon={full ? "exitFullscreen" : "fullscreen"}
          onClick={() => toggleFullscreen(props.rootRef.current)}
        />
      </div>
    </div>
  );
}

function ControlButton(props: {
  label: string;
  icon: IconName;
  onClick: () => void;
  primary?: boolean;
  pressed?: boolean;
  active?: boolean;
  controls?: string;
  children?: ReactNode;
}) {
  const cls = ["control-btn", props.primary && "primary", props.active && "on"].filter(Boolean).join(" ");
  return (
    <button
      type="button"
      className={cls}
      aria-label={props.label}
      title={props.label}
      aria-expanded={props.pressed === undefined ? undefined : props.pressed}
      aria-controls={props.controls}
      onClick={props.onClick}
    >
      <Icon name={props.icon} />
      {props.children}
    </button>
  );
}

/**
 * Keyboard shortcuts (and TV remote keys) while the player has focus, unless a control that
 * uses the key itself is focused: Space/K play-pause, ←/→ 10 s, ↑/↓ volume, F full screen,
 * M mute, C subtitles menu.
 */
export function handlePlayerKey(
  e: KeyboardEvent,
  video: HTMLVideoElement | null,
  root: HTMLElement | null,
  openSubtitles: () => void,
): boolean {
  if (!video || e.ctrlKey || e.metaKey || e.altKey) return false;
  const target = e.target as HTMLElement | null;
  const tag = target?.tagName;
  const onButton = tag === "BUTTON" || tag === "A";
  const onInput = tag === "INPUT" || tag === "SELECT" || tag === "TEXTAREA";
  const inMenu = Boolean(target?.closest(".player-menu"));
  const key = e.key;
  if ((key === " " || key === "Enter") && (onButton || onInput)) return false;
  if (inMenu && key.startsWith("Arrow")) return false;
  if (onInput && key.startsWith("Arrow")) return false;
  switch (key) {
    case " ":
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
      // Left/Right move focus between controls on a TV once a control is focused.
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
      openSubtitles();
      return true;
    default:
      return false;
  }
}
