import { itemImageUrl, type ImageKind, type ItemDetail, type MediaStream, type PlaybackInfo, type PlaybackRequest, type SessionInfo, type SubtitleTrack } from "@truckbed/api-client";
import { ArrowLeft, Cast, Info } from "lucide-react";
import { useEffect, useEffectEvent, useRef, useState, type ReactElement, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { useLocation, useNavigate, useSearchParams } from "react-router";
import { hasCode } from "@/api/client";
import { serverAnswers } from "@/api/connection";
import { reportProgress, sessionInfo, startPlayback, stopPlayback, type PlaybackState, type PlayerMessage, type SessionFate } from "@/api/playback";
import { usePlayerEvents } from "@/api/playerEvents";
import { usePlaylist } from "@/api/playlists";
import { useItem, usePreferences } from "@/api/queries";
import { useNextEpisode, useSeriesTrackPreferences, useSaveSeriesTrackPreferences } from "@/api/seriesPlayback";
import { NextEpisodePrompt } from "@/components/NextEpisodePrompt";
import { pickAudioTrack, pickSubtitleTrack, toAudioPreference, toSubtitlePreference, type SeriesTrackPreferences } from "@/lib/seriesPlayback";
import { clampOffset, formatOffset, OFFSET_STEP_MS } from "@/lib/subtitleOffset";
import { Button, IconButton } from "@/components/Button";
import { Menu, MenuItem, MenuLabel, MenuRadioGroup, MenuRadioItem, MenuSeparator } from "@/components/Menu";
import { PlayerNotices } from "@/components/PlayerNotices";
import { handlePlayerKey, PlayerControls, togglePlay, type PlayerKeyActions } from "@/components/PlayerControls";
import { PortalContainer } from "@/components/portal";
import { ErrorState } from "@/components/States";
import { i18n } from "@/i18n";
import { cx } from "@/lib/cx";
import { errorDetail } from "@/lib/errors";
import { channelsLabel, codecName, containerName, episodeLabel, formatBitrate, formatBytes, joinMeta, languageName } from "@/lib/format";
import { usePageTitle } from "@/lib/pageTitle";
import { queueMessages } from "@/lib/playerMessages";
import { useUser } from "@/lib/session";
import { arrowDir, closeOverlay, moveFocus } from "@/lib/spatialNav";
import { isTv } from "@/lib/tv";
import { bestVersion } from "@/lib/versions";
import { platform } from "@/platform";
import { detectCapabilities, screenHeight } from "@/platform/capabilities";
import { createPlayer, type Player as Engine, type PlayerEvent, type PlayerLevel, type PlayerMetadata, type PlayerStats, type PlayerSubtitle } from "@/player";
import { StallWatch } from "@/player/stalls";
import s from "./Player.module.css";

/**
 * The position and state are reported this often, paused or not (plus on play, pause, seek,
 * end and page hide): the reports are also what keeps a direct-play session alive.
 */
const REPORT_EVERY_MS = 10_000;

/** The engine events the player screen acts on. */
const ENGINE_EVENTS = ["ready", "pause", "play", "seeked", "seeking", "ended", "error"] as const satisfies readonly PlayerEvent[];

/** What the engine is doing, as progress reports say it. A finished title counts as paused. */
function playbackState(p: Engine): PlaybackState {
  if (p.paused || p.ended) return "paused";
  return p.loading ? "buffering" : "playing";
}

/**
 * A lost connection (DESIGN.md §8). Nothing is said while the buffer plays; once it's empty the
 * stream is started again up to `RECONNECT_ATTEMPTS` times, `RECONNECT_DELAY_MS` apart, each
 * given `RECONNECT_TIMEOUT_MS` to come back, before the failure message.
 */
const RECONNECT_ATTEMPTS = 3;
const RECONNECT_DELAY_MS = 2000;
const RECONNECT_TIMEOUT_MS = 15_000;
/** While the buffer still plays, the engine is asked this often to carry on loading. */
const QUIET_RETRY_MS = 3000;
/** A wait for picture this long makes the player ask the server whether it's still there. */
const STALL_PROBE_MS = 8000;

/** The engine can go on without the server for now: it has buffer ahead, or has finished. */
function canKeepPlaying(p: Engine): boolean {
  if (p.ended) return true;
  if (p.loading) return false;
  return p.bufferedEnd > p.currentTime + 1 || (p.duration > 0 && p.bufferedEnd >= p.duration - 0.5);
}

/** Burned-in subtitle timing restarts the stream this long after the last step. */
const OFFSET_SETTLE_MS = 800;

/** Quality caps offered in the menu. `auto`: the best this browser plays. */
const QUALITIES = [
  { id: "auto", maxHeight: null, maxBitrate: null },
  { id: "1080", maxHeight: 1080, maxBitrate: 8_000_000 },
  { id: "720", maxHeight: 720, maxBitrate: 4_000_000 },
  { id: "480", maxHeight: 480, maxBitrate: 2_000_000 },
  { id: "360", maxHeight: 360, maxBitrate: 1_000_000 },
] as const;
type QualityId = (typeof QUALITIES)[number]["id"];
const NO_LEVELS: readonly PlayerLevel[] = [];

/**
 * Whether to offer a resolution for a source this tall: only clearly below it (the server's
 * ABR ladder uses the same 90% rule), since Auto already plays the source's own size. Unknown
 * heights offer everything.
 */
function offersCap(height: number, sourceHeight: number | null | undefined): boolean {
  return !sourceHeight || height <= sourceHeight * 0.9;
}

/** What the viewer picked. Audio, quality and burned-in subtitles shape the stream: changing them starts a new session. */
type Choice = {
  audio: number | null;
  quality: QualityId;
  subtitle: string | null;
  /** Draw a text subtitle into the picture (original styling). Image subtitles the engine can't draw are always drawn in (`burnsIn`). */
  burn: boolean;
  forceTranscode: boolean;
  /** Ask for a stream with qualities to switch between: set when Auto gives up on one without (see `StallWatch`). */
  adaptive: boolean;
};

type Failure = {
  kind: "unsupported" | "network" | "server" | "remoteLimit" | "stopped" | "pausedTimeout";
  detail?: string;
  /** The message someone stopped the session with. */
  message?: PlayerMessage | null;
};

/** A URL with the playback's stream token (`ShellBridge.streamToken`), or as is without one. */
function withToken(url: string, token: string | null | undefined): string {
  if (!token) return url;
  return `${url}${url.includes("?") ? "&" : "?"}st=${encodeURIComponent(token)}`;
}

/**
 * Whether the server draws a track into the picture: an image track the engine can't draw
 * itself (no `nativeUrl`), or a text track the viewer asked to burn in (original styling).
 */
function burnsIn(track: SubtitleTrack, burn: boolean): boolean {
  return track.format === "image" ? !track.nativeUrl : burn;
}

/** The subtitles the engine can draw: WebVTT for text tracks, the original file where it draws that format (`nativeUrl`). */
function engineSubtitles(tracks: SubtitleTrack[], token: string | null | undefined): PlayerSubtitle[] {
  return tracks.flatMap((x): PlayerSubtitle[] => {
    const base = { key: x.key, language: x.language ?? undefined, label: subtitleLabel(x) };
    if (x.nativeUrl) return [{ ...base, url: withToken(x.nativeUrl, token), format: /\.sup$/i.test(x.nativeUrl) ? "pgs" : "ass" }];
    return x.format === "text" && x.url ? [{ ...base, url: withToken(x.url, token) }] : [];
  });
}

/** What's playing, for a shell's lock screen and media notification. */
function mediaMetadata(item: ItemDetail): PlayerMetadata {
  const series = item.parents.find((p) => p.kind === "series");
  const season = item.parents.find((p) => p.kind === "season");
  const subtitle =
    item.kind === "episode" ? joinMeta([series?.title, episodeLabel(season?.indexNumber, item.indexNumber, item.indexNumberEnd)]) : item.year ? String(item.year) : "";
  const kinds: ImageKind[] = item.kind === "episode" ? ["thumb", "poster", "backdrop"] : ["poster", "thumb", "backdrop"];
  const artworkUrl = kinds.map((k) => itemImageUrl(item, k, 512, window.location.origin)).find(Boolean) ?? undefined;
  return { title: item.title, ...(subtitle ? { subtitle } : {}), ...(artworkUrl ? { artworkUrl } : {}) };
}

/**
 * Whether the player can send the current source to another screen (the browser's Remote
 * Playback API: Chromium on Android, some TVs; plain files only). `source` identifies it.
 */
function useCastAvailable(player: Engine | null, source: string | null): boolean {
  // Keyed by source, so a new stream starts out unavailable until the player says otherwise.
  const [available, setAvailable] = useState<{ source: string; available: boolean } | null>(null);
  useEffect(() => {
    if (!player?.cast || !source) return;
    return player.cast.watch((a) => setAvailable({ source, available: a }));
  }, [player, source]);
  return Boolean(source && available?.source === source && available.available);
}

export default function Player({ id }: { id: number }) {
  const navigate = useNavigate();
  const item = useItem(id);
  // "default" is the first page of this visit (React Router): a /play link opened from
  // outside has nothing in the app to go back to, whatever the tab's history holds.
  const { key } = useLocation();
  const back = () => {
    if (key !== "default") void navigate(-1);
    else void navigate(`/item/${id}`, { replace: true });
  };
  if (item.error && !item.data)
    return (
      <div className={s.message}>
        <ErrorState error={item.error} onRetry={() => void item.refetch()} page />
      </div>
    );
  if (!item.data) return <div className={s.player} />;
  return <PlayerSetup key={id} item={item.data} onBack={back} />;
}

/**
 * The remote's D-pad in the player (DESIGN.md §8, §12.4). On a control, arrows move between
 * controls (Left/Right on the scrub bar and volume seek and set them instead). With no control
 * focused, Left/Right seek (`handlePlayerKey`); on a TV, Up/Down bring focus to Play/Pause.
 */
function dpad(e: KeyboardEvent, root: HTMLElement | null): boolean {
  const dir = arrowDir(e.key);
  const target = e.target as HTMLElement;
  if (!dir || !root || e.shiftKey || e.altKey || e.ctrlKey || e.metaKey || target.closest("[role=menu]")) return false;
  if (target !== root && root.contains(target) && target.tabIndex >= 0) {
    if (target.getAttribute("role") === "slider") return false;
    moveFocus(dir, target, root);
    return true;
  }
  if (!isTv() || dir === "left" || dir === "right") return false;
  root.querySelector<HTMLElement>("[data-player-primary]")?.focus();
  return true;
}

/** Loads what the viewer chose for this series before the player picks its first tracks. */
function PlayerSetup({ item, onBack }: { item: ItemDetail; onBack: () => void }) {
  const series = item.parents.find((p) => p.kind === "series");
  const prefs = useSeriesTrackPreferences(series?.id);
  if (series && prefs.isPending) return <div className={s.player} />;
  return <PlayerView item={item} onBack={onBack} initialPreferences={prefs.data?.preferences ?? null} />;
}

/** How often the player asks the server which renditions it can't encode in time. */
const SPEED_CHECK_MS = 3000;

/** A track title that only repeats a tag we print anyway ("Commentary") adds nothing. */
function sameText(a: string | null | undefined, b: string): boolean {
  return Boolean(a) && a!.trim().toLowerCase() === b.trim().toLowerCase();
}

function subtitleLabel(track: SubtitleTrack): string {
  const name = languageName(track.language);
  const commentary = i18n.t("tech.commentary");
  const base = track.title && !sameText(track.title, name) && !(track.isCommentary && sameText(track.title, commentary)) ? `${name} – ${track.title}` : name;
  const tags = joinMeta([
    track.isForced && i18n.t("player.forced"),
    track.isHearingImpaired && i18n.t("tech.sdh"),
    track.isCommentary && i18n.t("tech.commentary"),
    track.format === "image" && i18n.t("player.imageSubtitle"),
  ]);
  return tags ? `${base} (${tags})` : base;
}

function audioLabel(stream: MediaStream): string {
  const channels = channelsLabel(stream);
  // Files often name the track "Stereo" or "5.1": don't print that twice.
  const commentary = i18n.t("tech.commentary");
  const title =
    stream.title && !sameText(stream.title, channels ?? "") && !sameText(stream.title, languageName(stream.language)) && !(stream.isCommentary && sameText(stream.title, commentary))
      ? stream.title
      : null;
  return joinMeta([languageName(stream.language), codecName(stream.codec), channels, title, stream.isCommentary && commentary]);
}

/** Plain-language "how this is playing", for the quality menu and the playback-info overlay. */
function modeText(info: PlaybackInfo): string {
  if (info.mode === "direct") return i18n.t("player.modeDirect");
  if (info.mode === "remux") return i18n.t("player.modeRemux");
  return info.encoder && info.encoder !== "software" ? i18n.t("player.modeTranscodeGpu") : i18n.t("player.modeTranscodeCpu");
}

function PlayerView({ item, onBack, initialPreferences }: { item: ItemDetail; onBack: () => void; initialPreferences: SeriesTrackPreferences | null }) {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const videoRef = useRef<HTMLVideoElement>(null);
  /** The engine (`@/player`): the browser's, or a shell's native player. */
  const [player, setPlayer] = useState<Engine | null>(null);
  const playerRef = useRef<Engine | null>(null);
  const rootRef = useRef<HTMLDivElement>(null);
  const [root, setRoot] = useState<HTMLDivElement | null>(null);
  /** What the engine plays: its name, the renditions, the viewer's pick (-1: Auto) and the height playing (ABR). */
  const [stream, setStream] = useState<{ engine: string; levels: readonly PlayerLevel[]; level: number; height: number | null }>({
    engine: "",
    levels: [],
    level: -1,
    height: null,
  });
  const { levels, height: levelHeight } = stream;
  /** Renditions to choose between: a single one is nothing to switch to. */
  const ladder = levels.length > 1 ? levels : NO_LEVELS;
  const [session, setSession] = useState<SessionInfo | null>(null);
  /** How fast the server converts the rendition that's playing, once it has measured it. */
  const encoderSpeed = session?.renditions.find((r) => r.height === levelHeight)?.speed;
  const [showPlaybackInfo, setShowPlaybackInfo] = useState(false);
  const [stats, setStats] = useState<PlayerStats & { buffered: number }>({ buffered: 0, dropped: 0, decoded: 0 });
  const sessionRef = useRef<string | null>(null);
  /** The height cap the current session was started with (a quality pick), if any. */
  const sessionCap = useRef<{ id: string | null; maxHeight: number | null }>({ id: null, maxHeight: null });
  /** The last report sent (`state: null`: none yet, the position is where the stream started), so events that change nothing don't send it again. */
  const lastSent = useRef<{ positionMs: number; state: PlaybackState | null }>({ positionMs: -1, state: null });
  /** The engine has the current stream's start position: before that its position says nothing. */
  const streamReady = useRef(false);
  /** A playback request is out: the session id is about to change. */
  const starting = useRef(false);
  /** The session the server said had ended, once acted on (`sessionGone`). */
  const goneSession = useRef<string | null>(null);
  /** That session ended while paused or finished: the next play carries on in a new one. */
  const carryOnAtPlay = useRef<string | null>(null);
  const pendingSeek = useRef(0);
  const triedTranscode = useRef(false);
  const lastInput = useRef<"pointer" | "key">("pointer");
  /** Shortcut targets from the latest render (the key listener below is long-lived). */
  const keyActionsRef = useRef<PlayerKeyActions>({ cycleSubtitles: () => {}, cycleAudio: () => {}, next: () => {}, chapters: [] });
  const [params] = useSearchParams();
  const user = useUser();
  // Playing from a playlist (`?playlist=`): the player holds it as its queue, and the queue's
  // next entry is what comes next, not the series' next episode (docs/decisions.md#playlists).
  // At the playlist's end nothing comes next.
  const queueId = Number(params.get("playlist"));
  const inQueue = Number.isInteger(queueId) && queueId > 0 && user.playlists;
  const queue = usePlaylist(inQueue ? queueId : undefined).data;
  const queueAt = queue?.entries.findIndex((e) => e.item.id === item.id) ?? -1;
  const queueNext = queueAt >= 0 ? (queue?.entries[queueAt + 1] ?? null) : null;
  const seriesNext = useNextEpisode(item.kind === "episode" && !inQueue ? item.id : undefined).data?.episode ?? null;
  const next = inQueue ? (queueNext?.item ?? null) : seriesNext;
  const userPreferences = usePreferences();
  const savePreferences = useSaveSeriesTrackPreferences(item.parents.find((p) => p.kind === "series")?.id);
  const saved = useRef<SeriesTrackPreferences>(initialPreferences ?? { audio: null, subtitle: null });
  /** The first stream hasn't started yet: its subtitles are still to be picked. */
  const subtitlePending = useRef(true);
  /** A subtitle choice is remembered for the series (`saved.subtitle` means something). */
  const subtitleRemembered = useRef(initialPreferences !== null);
  // The default languages as playback starts; a change made meanwhile applies to the next title.
  const [languageDefaults] = useState(() => user.languageDefaults ?? null);
  const [promptCancelled, setPromptCancelled] = useState(false);
  /** Subtitle timing (positive = later). WebVTT shifts at once; burn-in waits for the user to stop stepping. */
  const [subtitleOffsetMs, setSubtitleOffsetMs] = useState(0);
  const [burnOffsetMs, setBurnOffsetMs] = useState(0);
  const [showDetails, setShowDetails] = useState(false);

  // `?file=` picks a version (details page "Play ▾"); otherwise the best for this device.
  const wantedFile = Number(params.get("file"));
  const file = item.files.find((f) => f.id === wantedFile) ?? bestVersion(item.files);
  const audios = file?.streams.filter((x) => x.kind === "audio") ?? [];
  const defaultAudio = audios.find((x) => x.isDefault) ?? audios[0];
  const videoStream = file?.streams.find((x) => x.kind === "video");
  const tParam = params.get("t");
  const initialMs = tParam !== null && !Number.isNaN(Number(tParam)) ? Number(tParam) * 1000 : item.userData.played ? 0 : item.userData.positionMs;
  const durationMs = file?.durationMs ?? item.runtimeMs ?? null;

  const [choice, setChoice] = useState<Choice>({
    audio: pickAudioTrack(initialPreferences?.audio, audios, languageDefaults),
    quality: "auto",
    subtitle: null,
    burn: false,
    forceTranscode: false,
    adaptive: false,
  });
  const [startAt, setStartAt] = useState(initialMs);
  const [info, setInfo] = useState<PlaybackInfo | null>(null);
  const [failure, setFailure] = useState<Failure | null>(null);
  const [ended, setEnded] = useState(false);
  const [idle, setIdle] = useState(false);
  const [attempt, setAttempt] = useState(0);
  // The connection: `null` is fine, 0 is lost while the buffer still plays (nothing shown),
  // 1 and up is the retry being shown.
  const [reconnect, setReconnect] = useState<number | null>(null);
  const lostDetail = useRef<string | undefined>(undefined);
  const [menuOpen, setMenuOpen] = useState(false);
  /** Messages for the viewer, oldest first, until dismissed. */
  const [messages, setMessages] = useState<readonly PlayerMessage[]>([]);
  const dismissMessage = () => setMessages((m) => m.slice(1));

  const season = item.parents.find((p) => p.kind === "season");
  const series = item.parents.find((p) => p.kind === "series");
  const heading = item.kind === "episode" && series ? series.title : item.title;
  const subheading =
    item.kind === "episode" ? joinMeta([episodeLabel(season?.indexNumber, item.indexNumber, item.indexNumberEnd), item.title]) : item.year ? String(item.year) : "";
  usePageTitle(heading);

  const subtitleTrack = info?.subtitles.find((x) => x.key === choice.subtitle) ?? null;
  const burnKey = subtitleTrack && burnsIn(subtitleTrack, choice.burn) ? subtitleTrack.key : null;
  const castAvailable = useCastAvailable(player, info?.url ?? null);

  // The engine lives as long as the player screen; it claims the remote's media keys meanwhile.
  useEffect(() => {
    const p = createPlayer(videoRef.current!);
    playerRef.current = p;
    setPlayer(p);
    platform.mediaKeys(true);
    const offStream = p.on("stream", () =>
      setStream({ engine: p.engine, levels: [...p.levels], level: p.level, height: p.levels[p.playingLevel]?.height ?? null }),
    );
    return () => {
      offStream();
      platform.mediaKeys(false);
      p.destroy();
    };
  }, []);

  /** The connection failed, or failed again: quiet while there's buffer, else the next retry, and the message after the last. */
  const connectionLost = (detail?: string) => {
    if (detail) lostDetail.current = detail;
    const p = playerRef.current;
    if (!reconnect) {
      // An engine that can't carry on loading has stopped at the error: its buffer is no use.
      setReconnect(p?.retry && canKeepPlaying(p) ? 0 : 1);
    } else if (reconnect < RECONNECT_ATTEMPTS) {
      setReconnect(reconnect + 1);
    } else {
      setReconnect(null);
      setFailure({ kind: "network", detail: lostDetail.current });
    }
  };
  const lostAgain = useEffectEvent(connectionLost);
  /** Starting the stream failed: one more failed retry if the connection is the trouble, else the server said no. */
  const startFailed = useEffectEvent((e: unknown) => {
    if (reconnect !== null && hasCode(e, "network")) {
      connectionLost(errorDetail(e));
      return;
    }
    setReconnect(null);
    setFailure({ kind: hasCode(e, "remote_stream_limit") ? "remoteLimit" : "server", detail: errorDetail(e) });
  });

  // Start (or restart) a playback session whenever something that shapes the stream changes.
  useEffect(() => {
    if (!file || !player) return;
    let cancelled = false;
    const quality = QUALITIES.find((q) => q.id === choice.quality) ?? QUALITIES[0];
    const body: PlaybackRequest = {
      fileId: file.id,
      startMs: Math.max(0, Math.round(startAt)),
      audioStreamIndex: choice.audio !== defaultAudio?.index ? choice.audio : null,
      burnSubtitle: burnKey,
      subtitleOffsetMs: burnKey ? burnOffsetMs : 0,
      forceTranscode: choice.forceTranscode,
      adaptive: choice.adaptive,
      preferredMaxHeight: screenHeight(),
      capabilities: { ...detectCapabilities(), maxHeight: quality.maxHeight, maxBitrate: quality.maxBitrate },
      // The stream being replaced gives its transcode slot to this one.
      ...(sessionRef.current ? { replacesSession: sessionRef.current } : {}),
      // Only a shell's player that can't send the session cookie asks for a token.
      ...(platform.streamToken ? { streamToken: true } : {}),
    };
    starting.current = true;
    void (async () => {
      let started: PlaybackInfo;
      try {
        started = await startPlayback(item.id, body);
      } catch (e) {
        if (!cancelled) {
          starting.current = false;
          startFailed(e);
        }
        return;
      }
      if (cancelled) {
        stopPlayback(started.sessionId);
        return;
      }
      starting.current = false;
      // The session this one replaced (`replacesSession`) is gone: the server carried it on.
      sessionRef.current = started.sessionId ?? null;
      sessionCap.current = { id: started.sessionId ?? null, maxHeight: quality.maxHeight };
      pendingSeek.current = startAt;
      setInfo(started);
      if (subtitlePending.current) {
        subtitlePending.current = false;
        const audioLanguage = audios.find((a) => a.index === choice.audio)?.language;
        const selected = pickSubtitleTrack(initialPreferences?.subtitle, started.subtitles, languageDefaults, audioLanguage);
        const track = started.subtitles.find((x) => x.key === selected.key);
        if (track) {
          // `burn` records only an explicit burn-in of a text track (the menu's "original styling").
          setChoice((c) => ({ ...c, subtitle: track.key, burn: track.format === "text" && selected.burn }));
          if (burnsIn(track, selected.burn)) return;
        }
      }
      const token = started.streamToken;
      streamReady.current = false;
      player.load({
        url: withToken(started.url, token),
        kind: started.mode === "direct" ? "file" : "hls",
        startSec: startAt / 1000,
        hasVideo: Boolean(videoStream),
        subtitles: engineSubtitles(started.subtitles, token),
        metadata: mediaMetadata(item),
      });
    })();
    return () => {
      cancelled = true;
    };
    // `startAt` is read when a restart happens; it doesn't cause one by itself.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [player, item.id, file?.id, choice.audio, choice.quality, choice.forceTranscode, choice.adaptive, burnKey, burnKey ? burnOffsetMs : 0, attempt]);

  // Encoder feedback: keep Auto off renditions the server can't encode in
  // realtime. Engines pick by bandwidth only; this caps them below the slow ones.
  useEffect(() => {
    const id = info?.sessionId;
    if (!id || !player) return;
    const check = () => {
      // The engine needs the manifest first; the next check catches it.
      if (player.level !== -1 || player.levels.length === 0 || document.visibilityState === "hidden") return;
      void sessionInfo(id).then((s) => {
        if (!s || sessionRef.current !== id) return;
        setSession(s);
        const slow = new Set(s.renditions.filter((r) => r.slow).map((r) => r.height));
        // Levels are ordered by bitrate, lowest first: cap at the best one that keeps up.
        let cap = -1;
        player.levels.forEach((l, i) => {
          if (!slow.has(l.height)) cap = i;
        });
        player.setLevelCap(slow.size === 0 || cap === player.levels.length - 1 ? -1 : Math.max(0, cap));
      });
    };
    // At once: speeds measured in earlier sessions already rule renditions out, so the
    // first level picked isn't a 4K tone-mapped encode that runs at 0.4x.
    check();
    const timer = window.setInterval(check, SPEED_CHECK_MS);
    return () => window.clearInterval(timer);
  }, [player, info?.sessionId]);

  // A resolution picked while the stream had no renditions, or "Try a lower quality", caps the
  // session. Once its renditions arrive, hold the best one under the cap: a picked resolution
  // is a fixed pick, the same as picking a rendition (Auto lifts it, see the quality menu).
  const pinnedSession = useRef<string | null>(null);
  useEffect(() => {
    const id = info?.sessionId;
    // The cap the session was started with: `choice` runs ahead of `info` during a restart.
    const cap = sessionCap.current.id === id ? sessionCap.current.maxHeight : null;
    if (!player || !id || !cap || levels.length === 0 || pinnedSession.current === id) return;
    pinnedSession.current = id;
    // Lowest bitrate first: the last one under the cap is the best.
    let best = -1;
    levels.forEach((l, i) => {
      if (l.height <= cap) best = i;
    });
    if (best !== -1 && player.level === -1) player.setLevel(best);
  }, [player, levels, info?.sessionId]);

  // Playback information overlay (`I`): measurements from the engine.
  useEffect(() => {
    if (!showPlaybackInfo || !player) return;
    const update = () => setStats({ buffered: Math.max(0, player.bufferedEnd - player.currentTime), ...player.stats() });
    update();
    const timer = window.setInterval(update, 1000);
    return () => window.clearInterval(timer);
  }, [showPlaybackInfo, player]);

  // A native picture under a transparent page: everything behind the player screen goes
  // transparent too while it's open (`Player.surface`).
  const underPage = player?.surface === "under-page";
  useEffect(() => {
    if (!underPage) return;
    const html = document.documentElement;
    html.setAttribute("data-player-surface", "under-page");
    return () => html.removeAttribute("data-player-surface");
  }, [underPage]);

  // Picture-in-picture hint for the shell: while a source with a picture plays.
  const [playing, setPlaying] = useState(false);
  useEffect(() => {
    if (!player) return;
    const update = () => setPlaying(!player.paused && !player.ended && !player.error);
    update();
    const offs = (["play", "pause", "ended", "error", "state"] as const).map((e) => player.on(e, update));
    return () => offs.forEach((off) => off());
  }, [player]);
  const pipEligible = playing && Boolean(videoStream) && !failure;
  const pipSent = useRef(false);
  useEffect(() => {
    if (pipEligible === pipSent.current) return;
    pipSent.current = pipEligible;
    platform.pipHint(pipEligible);
  }, [pipEligible]);
  useEffect(
    () => () => {
      if (pipSent.current) platform.pipHint(false);
      pipSent.current = false;
    },
    [],
  );


  /** Restart the stream at the current position with new choices. */
  const restart = (patch: Partial<Choice>) => {
    resume();
    setChoice((c) => ({ ...c, ...patch }));
  };

  /** Before a restart: pick up where playback is now, and drop the last failure. */
  const resume = () => {
    const p = playerRef.current;
    if (p && p.currentTime > 0) setStartAt(p.currentTime * 1000);
    setFailure(null);
    setShowDetails(false);
  };

  /** Start the stream again where playback is, as it was chosen. */
  const startAgain = () => {
    resume();
    setAttempt((a) => a + 1);
  };

  // Lost, but the buffer still plays: say nothing, keep asking the engine to carry on, and
  // watch for the buffer growing again (back) or running out (time to show the retries).
  useEffect(() => {
    if (reconnect !== 0 || !player) return;
    const mark = player.bufferedEnd;
    const check = () => {
      if (!canKeepPlaying(player)) setReconnect(1);
      else if (!player.error && player.bufferedEnd > mark + 0.5) setReconnect(null);
    };
    const off = player.on("state", check);
    const timer = window.setInterval(() => {
      check();
      player.retry?.();
    }, QUIET_RETRY_MS);
    return () => {
      off();
      window.clearInterval(timer);
    };
  }, [reconnect, player]);

  // A retry on show: start the stream again where it stopped. It worked when the new source is
  // ready (or the engine got going by itself); another failure or no answer is the next retry.
  const retryStart = useEffectEvent(() => startAgain());
  useEffect(() => {
    if (!reconnect || !player) return;
    const back = () => setReconnect(null);
    const offs = [
      player.on("ready", back),
      player.on("state", () => {
        if (!player.error && canKeepPlaying(player)) back();
      }),
    ];
    const start = window.setTimeout(retryStart, RECONNECT_DELAY_MS);
    const giveUp = window.setTimeout(lostAgain, RECONNECT_DELAY_MS + RECONNECT_TIMEOUT_MS);
    return () => {
      offs.forEach((off) => off());
      window.clearTimeout(start);
      window.clearTimeout(giveUp);
    };
  }, [reconnect, player]);

  // Browsers playing a file don't report a lost connection, they wait. A wait this long makes
  // the player ask the server itself; no answer is a lost connection with an empty buffer.
  useEffect(() => {
    if (!player || reconnect !== null || failure) return;
    let since: number | null = null;
    let asking = false;
    let gone = false;
    const timer = window.setInterval(() => {
      if (!player.loading || player.error) {
        since = null;
        return;
      }
      since ??= Date.now();
      if (asking || Date.now() - since < STALL_PROBE_MS) return;
      asking = true;
      void serverAnswers(STALL_PROBE_MS).then((answers) => {
        asking = false;
        since = null;
        if (!answers && !gone && player.loading) lostAgain();
      });
    }, 1000);
    return () => {
      gone = true;
      window.clearInterval(timer);
    };
  }, [player, reconnect, failure]);

  // Auto on a stream with nothing to switch down to (the original file, or a copy with no
  // renditions under it): if it keeps running out of buffer, move to a stream with lower
  // renditions at the same position, once per playback. From there Auto adapts as usual.
  const watchStalls = Boolean(info && info.mode !== "transcode" && ladder.length === 0 && choice.quality === "auto" && !choice.adaptive && !failure);
  const goAdaptive = useEffectEvent(() => restart({ adaptive: true }));
  useEffect(() => {
    if (!watchStalls || !player) return;
    const watch = new StallWatch();
    let done = false;
    const verdict = (tooMuch: boolean) => {
      if (!tooMuch || done) return;
      done = true;
      goAdaptive();
    };
    const offs = [
      player.on("state", () => verdict(watch.update({ loading: player.loading, paused: player.paused }, Date.now()))),
      player.on("seeking", () => watch.seek()),
    ];
    const timer = window.setInterval(() => verdict(watch.tick(Date.now())), 500);
    return () => {
      offs.forEach((off) => off());
      window.clearInterval(timer);
    };
  }, [watchStalls, player, info?.url]);

  // What the device plays changed (a shell's `capabilities` event): restart where playback
  // is, so the server decides again with fresh capabilities.
  const onCapabilities = useEffectEvent(startAgain);
  useEffect(() => platform.on("capabilities", () => onCapabilities()), []);

  /**
   * The server says session `id` isn't live any more. Stopped by someone else (with their
   * message, if any) or paused for too long: playback stops and says so, and Retry starts it
   * again. Ended by itself (it went quiet, e.g. a tab put to sleep; the server restarted):
   * playback carries on in a new session at the same position, at once while playing, at the
   * next play while paused or finished, so nothing reloads under a viewer who paused. Acts
   * once per session.
   */
  const sessionGone = useEffectEvent((id: string, fate: Exclude<SessionFate, "live">, message: PlayerMessage | null) => {
    // A start that is out brings a new session by itself; a later report asks again if not.
    if (id !== sessionRef.current || goneSession.current === id || starting.current) return;
    goneSession.current = id;
    const p = playerRef.current;
    if (fate === "stopped" || fate === "paused_timeout") {
      p?.pause();
      setReconnect(null);
      setFailure(fate === "stopped" ? { kind: "stopped", message } : { kind: "pausedTimeout" });
      return;
    }
    // Retry and the reconnect attempts start a session themselves.
    if (failure || reconnect !== null) return;
    if (!p) return;
    if (p.paused || p.ended) carryOnAtPlay.current = id;
    else startAgain();
  });

  /** Playing again after the session ended while paused: this is when the new one starts. */
  const carryOn = () => {
    const p = playerRef.current;
    if (!carryOnAtPlay.current || !p || p.paused || p.ended) return;
    const current = carryOnAtPlay.current === sessionRef.current && !starting.current;
    carryOnAtPlay.current = null;
    if (current) startAgain();
  };

  /**
   * Tells the server where the player is and what it's doing. `always`: the timer's reports and
   * a change of state go out even at an unchanged position; other callers skip a report that
   * says nothing new.
   */
  const report = useEffectEvent(({ always = false, keepalive = false, atEnd = false } = {}) => {
    const p = playerRef.current;
    // Before the stream is ready the engine's position isn't the playback's: sending it could
    // replace the position to resume at.
    if (!p || !streamReady.current) return;
    const duration = durationMs ?? (p.duration ? Math.round(p.duration * 1000) : null);
    const positionMs = atEnd && duration ? duration : Math.round(p.currentTime * 1000);
    if (positionMs <= 0) return;
    const state = playbackState(p);
    if (!always && (lastSent.current.state === null || state === lastSent.current.state) && Math.abs(positionMs - lastSent.current.positionMs) < 1000) return;
    lastSent.current = { positionMs, state };
    const sessionId = sessionRef.current;
    void reportProgress(item.id, { positionMs, durationMs: duration, sessionId, state }, keepalive).then((answer) => {
      if (answer.messages.length) setMessages((queue) => queueMessages(queue, answer.messages));
      if (answer.fate !== "live" && sessionId) sessionGone(sessionId, answer.fate, answer.stopMessage);
    });
  });

  // A message for the viewer is waiting on the server: report now, and it comes with the answer.
  const { stopping, messages: messagesWaiting } = usePlayerEvents(user.id);
  useEffect(() => {
    if (messagesWaiting) report({ always: true });
  }, [messagesWaiting]);

  // Periodic reports, plus a final one when the page is hidden or the player unmounts. The
  // session ends with the player; a page that comes back from the browser's page cache
  // learns so from its next report and carries on in a new one.
  useEffect(() => {
    const timer = window.setInterval(() => report({ always: true }), REPORT_EVERY_MS);
    const onPageHide = () => {
      report({ keepalive: true });
      stopPlayback(sessionRef.current);
    };
    const onVisibility = () => {
      if (document.visibilityState === "hidden") report({ keepalive: true });
    };
    window.addEventListener("pagehide", onPageHide);
    document.addEventListener("visibilitychange", onVisibility);
    return () => {
      window.clearInterval(timer);
      window.removeEventListener("pagehide", onPageHide);
      document.removeEventListener("visibilitychange", onVisibility);
      report({ keepalive: true });
      stopPlayback(sessionRef.current);
    };
  }, []);

  // Esc (or a TV remote's Back) dismisses a message, then goes back; in full screen the
  // browser leaves full screen first, and open menus close themselves. Other keys:
  // `handlePlayerKey`.
  const messageShowing = messages.length > 0;
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      lastInput.current = "key";
      setIdle(false);
      if (e.defaultPrevented) return;
      if ((e.key === "i" || e.key === "I") && !e.altKey && !e.ctrlKey && !e.metaKey) {
        e.preventDefault();
        setIdle(false);
        setShowPlaybackInfo((v) => !v);
        return;
      }
      // A remote's Back (webOS, Tizen, Backspace) works like Esc, but also closes menus and
      // leaves full screen by leaving the player.
      if (e.key === "Escape" || platform.isBackKey(e)) {
        // A message over the picture closes before anything else.
        if (messageShowing) {
          e.preventDefault();
          setMessages((m) => m.slice(1));
          return;
        }
        if (showPlaybackInfo) {
          setShowPlaybackInfo(false);
          return;
        }
        if (menuOpen) {
          if (e.key !== "Escape") {
            e.preventDefault();
            closeOverlay();
          }
          return;
        }
        if (platform.fullscreen.active() && e.key === "Escape") return;
        e.preventDefault();
        onBack();
        return;
      }
      if (dpad(e, rootRef.current)) {
        e.preventDefault();
        return;
      }
      if (handlePlayerKey(e, playerRef.current, rootRef.current, keyActionsRef.current)) e.preventDefault();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onBack, menuOpen, showPlaybackInfo, messageShowing]);

  // Hide the controls after 3 s without input while playing (DESIGN.md §8). Keyboard and
  // remote focus keeps them up; focus left behind by a mouse click doesn't.
  useEffect(() => {
    if (idle || menuOpen) return;
    const timer = window.setTimeout(() => {
      if (!playerRef.current || playerRef.current.paused) return;
      const active = document.activeElement as HTMLElement | null;
      const root = rootRef.current;
      if (active && root && active !== root && root.contains(active)) {
        // On a TV the controls hide with focus on the player, so Left/Right seek again.
        if (isTv()) root.focus({ preventScroll: true });
        else if (lastInput.current === "pointer") active.blur();
      }
      setIdle(true);
    }, 3000);
    return () => window.clearTimeout(timer);
  }, [idle, menuOpen]);

  // Show the chosen subtitle the engine draws (WebVTT, or its own format), at the chosen timing.
  const showKey = subtitleTrack && !burnKey && (subtitleTrack.nativeUrl || subtitleTrack.format === "text") ? subtitleTrack.key : null;
  useEffect(() => player?.setSubtitle(showKey), [player, showKey]);
  useEffect(() => player?.setSubtitleOffset?.(subtitleOffsetMs), [player, subtitleOffsetMs]);
  // Timing works for burned-in subtitles (the server) and for engines that can shift theirs.
  const canTime = Boolean(burnKey) || Boolean(player?.setSubtitleOffset);

  // A native engine lifts its subtitles clear of the controls while they show.
  const controlsVisible = !idle && !failure;
  useEffect(() => player?.setControlsVisible?.(controlsVisible), [player, controlsVisible]);

  // Subtitle timing for burn-in: the server redraws the stream, so restart once the user
  // stops stepping rather than on every step.
  useEffect(() => {
    if (!burnKey || subtitleOffsetMs === burnOffsetMs) return;
    const timer = window.setTimeout(() => {
      resume();
      setBurnOffsetMs(subtitleOffsetMs);
    }, OFFSET_SETTLE_MS);
    return () => window.clearTimeout(timer);
  }, [burnKey, subtitleOffsetMs, burnOffsetMs]);

  /** The browser couldn't play what it got: try once more with server conversion. */
  const unsupported = (detail?: string) => {
    if (!triedTranscode.current && info?.mode !== "transcode") {
      triedTranscode.current = true;
      restart({ forceTranscode: true });
      return;
    }
    setFailure({ kind: "unsupported", detail });
  };

  // What the engine reports, handled with this render's state (the subscription is long-lived).
  const onEngineEvent = useEffectEvent((name: (typeof ENGINE_EVENTS)[number]) => {
    switch (name) {
      case "ready":
        streamReady.current = true;
        // The start position is where watching already was: only a move away from it is news.
        lastSent.current = { positionMs: pendingSeek.current, state: null };
        break;
      case "pause":
        setIdle(false);
        report({ always: true });
        break;
      case "play":
        setEnded(false);
        setPromptCancelled(false);
        report({ always: true });
        carryOn();
        break;
      case "seeked":
        report();
        // Seeking back from the end plays on without a `play` event.
        carryOn();
        break;
      case "seeking":
        // Seeking back from the end dismisses the next-episode prompt.
        if (player && player.currentTime < player.duration - 0.5) setEnded(false);
        break;
      case "ended":
        setEnded(true);
        setIdle(false);
        report({ atEnd: true });
        break;
      case "error": {
        const e = player?.error;
        if (!e) return;
        if (e.kind === "network") connectionLost(e.detail);
        else unsupported(e.code === "no-picture" ? t("player.noPicture") : e.detail);
      }
    }
  });
  useEffect(() => {
    if (!player) return;
    const offs = ENGINE_EVENTS.map((name) => player.on(name, () => onEngineEvent(name)));
    return () => offs.forEach((off) => off());
  }, [player]);

  const goNext = () => {
    if (next) void navigate(`/play/${next.id}?t=0${inQueue ? `&playlist=${queueId}` : ""}`, { replace: true });
  };
  // The next episode may open the next season; its season number is only known if it's this one.
  // A queue's entry says its series and season itself.
  const nextLabel = queueNext
    ? queueNext.item.kind === "episode"
      ? joinMeta([queueNext.seriesTitle, episodeLabel(queueNext.seasonNumber, queueNext.item.indexNumber, queueNext.item.indexNumberEnd), queueNext.item.title])
      : queueNext.item.title
    : next
      ? joinMeta([episodeLabel(next.parentId === season?.id ? season?.indexNumber : undefined, next.indexNumber, next.indexNumberEnd), next.title])
      : "";

  /** Choose a subtitle (`null` = off) and remember it for the series. */
  const selectSubtitle = (key: string | null, burn: boolean) => {
    const track = info?.subtitles.find((x) => x.key === key);
    if (series) {
      saved.current = { ...saved.current, subtitle: track ? toSubtitlePreference(track, burn) : null };
      subtitleRemembered.current = true;
      savePreferences.mutate(saved.current);
    }
    const willBurn = Boolean(track && burnsIn(track, burn));
    // The stream changes only when burn-in starts, stops or switches track.
    if (willBurn || burnKey) restart({ subtitle: key, burn });
    else setChoice((c) => ({ ...c, subtitle: key, burn }));
  };

  /** Choose an audio track and remember it for the series. */
  const selectAudio = (index: number) => {
    const track = audios.find((a) => a.index === index);
    if (series && track) {
      // One document holds both choices: with no subtitle choice in it yet, the subtitles on
      // screen (none, or what the default languages picked) are remembered with the audio,
      // rather than an empty one that would mean Off for the rest of the series.
      const showing = info?.subtitles.find((x) => x.key === choice.subtitle);
      const subtitle = subtitleRemembered.current ? saved.current.subtitle : showing ? toSubtitlePreference(showing, choice.burn) : null;
      saved.current = { audio: toAudioPreference(track), subtitle };
      subtitleRemembered.current = true;
      savePreferences.mutate(saved.current);
    }
    restart({ audio: index });
  };

  const keyActions: PlayerKeyActions = {
    cycleSubtitles: () => {
      const keys = [null, ...(info?.subtitles.map((x) => x.key) ?? [])];
      const at = keys.indexOf(choice.subtitle);
      selectSubtitle(keys[(at + 1) % keys.length] ?? null, false);
    },
    cycleAudio: () => {
      if (audios.length < 2) return;
      const at = audios.findIndex((a) => a.index === choice.audio);
      selectAudio(audios[(at + 1) % audios.length]!.index);
    },
    next: goNext,
    chapters: info?.chapters ?? file?.chapters ?? [],
  };
  useEffect(() => {
    keyActionsRef.current = keyActions;
  });

  const topBar = (
    <div className={s.top}>
      <IconButton icon={ArrowLeft} label={t("common.back")} onClick={onBack} variant="overlay" size="lg" />
      <div className={s.titles}>
        <h1 className={s.title}>{heading}</h1>
        {subheading && <span className={s.subtitle}>{subheading}</span>}
      </div>
      {castAvailable && (
        <IconButton
          icon={Cast}
          label={t("player.cast")}
          onClick={() => player?.cast?.prompt()}
          variant="overlay"
          size="lg"
        />
      )}
      <IconButton icon={Info} label={t("player.playbackInfo")} pressed={showPlaybackInfo} onClick={() => setShowPlaybackInfo((v) => !v)} variant="overlay" size="lg" aria-keyshortcuts="I" />
    </div>
  );

  const subtitlesMenu = (trigger: ReactNode) => (
    <Menu trigger={trigger as ReactElement} side="top" label={t("player.subtitles")} onOpenChange={setMenuOpen}>
      <MenuLabel>{t("player.subtitles")}</MenuLabel>
      <MenuRadioGroup
        value={choice.subtitle ? `${choice.subtitle}|${choice.burn ? "burn" : ""}` : "off"}
        onValueChange={(v) => {
          const [key, how] = v === "off" ? [null, ""] : (v.split("|") as [string, string]);
          selectSubtitle(key, how === "burn");
        }}
      >
        <MenuRadioItem value="off">{t("player.off")}</MenuRadioItem>
        {info?.subtitles.map((x) => (
          <MenuRadioItem key={x.key} value={`${x.key}|`}>
            {subtitleLabel(x)}
          </MenuRadioItem>
        ))}
        {info?.subtitles
          .filter((x) => x.styled)
          .map((x) => (
            <MenuRadioItem key={`${x.key}-burn`} value={`${x.key}|burn`}>
              {t("player.originalStyling", { track: subtitleLabel(x) })}
            </MenuRadioItem>
          ))}
      </MenuRadioGroup>
      {canTime && (
        <>
          <MenuSeparator />
          <MenuLabel>{t("player.advanced")}</MenuLabel>
          <p className={s.mode} aria-live="polite">
            {t("player.subtitleTiming", { offset: formatOffset(subtitleOffsetMs) })}
          </p>
          <MenuItem keepOpen disabled={!choice.subtitle} onSelect={() => setSubtitleOffsetMs((o) => clampOffset(o - OFFSET_STEP_MS))}>
            {t("player.subtitlesEarlier", { step: formatOffset(OFFSET_STEP_MS, false) })}
          </MenuItem>
          <MenuItem keepOpen disabled={!choice.subtitle} onSelect={() => setSubtitleOffsetMs((o) => clampOffset(o + OFFSET_STEP_MS))}>
            {t("player.subtitlesLater", { step: formatOffset(OFFSET_STEP_MS, false) })}
          </MenuItem>
          <MenuItem keepOpen disabled={subtitleOffsetMs === 0} onSelect={() => setSubtitleOffsetMs(0)}>
            {t("player.subtitleTimingReset")}
          </MenuItem>
        </>
      )}
    </Menu>
  );

  const audioMenu = (trigger: ReactNode) => (
    <Menu trigger={trigger as ReactElement} side="top" label={t("player.audio")} onOpenChange={setMenuOpen}>
      <MenuLabel>{t("player.audio")}</MenuLabel>
      <MenuRadioGroup value={String(choice.audio ?? "")} onValueChange={(v) => selectAudio(Number(v))}>
        {audios.map((a) => (
          <MenuRadioItem key={a.index} value={String(a.index)}>
            {audioLabel(a)}
          </MenuRadioItem>
        ))}
      </MenuRadioGroup>
    </Menu>
  );

  const qualityMenu = (trigger: ReactNode) => (
    <Menu trigger={trigger as ReactElement} side="top" label={t("player.quality")} onOpenChange={setMenuOpen}>
      <MenuLabel>{t("player.quality")}</MenuLabel>
      <MenuRadioGroup
        value={ladder.length ? (stream.level === -1 ? "auto" : String(stream.level)) : choice.quality}
        onValueChange={(v) => {
          if (v === "auto" && choice.quality !== "auto") {
            // Under a resolution picked before there were renditions (or "Try a lower
            // quality"), the session itself is capped: Auto starts an uncapped one.
            restart({ quality: "auto" });
          } else if (player && ladder.length) {
            // Renditions share one timeline: switch without restarting the session.
            player.setLevel(v === "auto" ? -1 : Number(v));
          } else restart({ quality: v as QualityId });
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
              maxHeight !== null && (id === choice.quality || offersCap(maxHeight, videoStream?.height))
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

  if (!file)
    return (
      <div className={s.message}>
        {topBar}
        <ErrorState error={undefined} title={t("player.nothingToPlay")} />
      </div>
    );

  return (
    <PortalContainer.Provider value={root}>
      <div
        ref={(el) => {
          rootRef.current = el;
          setRoot(el);
        }}
        className={cx(s.player, idle && s.idle, underPage && s.underPage)}
        // Over video: dark whatever the theme (styles/themes.css).
        data-on-media=""
        // Its keys are its own (see `dpad`); the app's remote navigation stays out.
        data-nav-manual=""
        tabIndex={-1}
        onMouseMove={() => setIdle(false)}
        onPointerDown={() => {
          lastInput.current = "pointer";
          setIdle(false);
        }}
      >
        {/* The engine adds caption <track>s per session (`@/player/web.ts`); the rule can't see them. */}
        {/* eslint-disable-next-line jsx-a11y/media-has-caption */}
        <video
          ref={videoRef}
          className={s.video}
          data-cue-size={userPreferences.data?.subtitleSize ?? "medium"}
          data-cue-box={userPreferences.data?.subtitleBackground === false ? "off" : "on"}
          data-cue-color={userPreferences.data?.subtitleColor ?? "white"}
          data-cue-edge={userPreferences.data?.subtitleEdge ?? "outline"}
          autoPlay
          playsInline
          preload="auto"
          onClick={() => togglePlay(player)}
          onDoubleClick={() => platform.fullscreen.toggle(rootRef.current)}
        />
        {topBar}
        <PlayerNotices stopping={stopping} messages={messages} onDismiss={dismissMessage} />
        {!failure && (
          <PlayerControls
            hidden={idle}
            player={player}
            rootRef={rootRef}
            durationMs={durationMs}
            chapters={info?.chapters ?? file.chapters ?? []}
            subtitlesOn={Boolean(choice.subtitle)}
            reconnecting={reconnect && !failure ? { attempt: reconnect, total: RECONNECT_ATTEMPTS } : null}
            subtitlesMenu={subtitlesMenu}
            audioMenu={audioMenu}
            qualityMenu={qualityMenu}
            next={next ? { label: nextLabel, onPlay: goNext, highlight: ended, queue: inQueue } : null}
          />
        )}
        {showPlaybackInfo && info && (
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
              <dd>{joinMeta([containerName(file.container), videoStream && codecName(videoStream.codec), videoStream && `${videoStream.width}×${videoStream.height}`, file.size ? formatBytes(file.size) : null])}</dd>
              <dt>{t("player.infoPlayer")}</dt>
              <dd>{joinMeta([stream.engine, platform.name !== "browser" && platform.name])}</dd>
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
              <dd>{joinMeta([levelHeight ? t("player.qualityHeight", { height: levelHeight }) : null, levels.find((l) => l.height === levelHeight) && formatBitrate(levels.find((l) => l.height === levelHeight)!.bitrate), info.encoder])}</dd>
              <dt>{t("player.infoBuffer")}</dt>
              <dd>{t("player.infoSeconds", { count: Math.round(stats.buffered) })}</dd>
              <dt>{t("player.infoFrames")}</dt>
              <dd>{t("player.infoDropped", { dropped: stats.dropped, decoded: stats.decoded })}</dd>
              {info.mode === "transcode" && typeof encoderSpeed === "number" && (
                <>
                  <dt>{t("player.infoEncoderSpeed")}</dt>
                  <dd>{t("activity.speed", { speed: encoderSpeed.toFixed(2) })}</dd>
                </>
              )}
            </dl>
          </aside>
        )}
        {failure && (
          <div className={s.failure} role="alert">
            <h2 className={s.failureTitle}>
              {failure.kind === "unsupported"
                ? t("player.cantPlay")
                : failure.kind === "server"
                  ? t("player.cantStart")
                  : failure.kind === "remoteLimit"
                    ? t("player.remoteLimit")
                    : failure.kind === "stopped"
                    ? t("player.stoppedByAdmin")
                    : failure.kind === "pausedTimeout"
                      ? t("player.pausedTooLong")
                      : t("player.interrupted")}
            </h2>
            {failure.message && (
              <div className={s.failureMessage}>
                <p className={s.failureKicker}>{t("player.messageFrom", { name: failure.message.senderName })}</p>
                <p className={s.failureText}>{failure.message.text}</p>
              </div>
            )}
            {failure.kind === "remoteLimit" && <p className={s.failureHelp}>{t("player.remoteLimitHelp")}</p>}
            {failure.kind === "unsupported" && (
              <p className={s.failureBody}>
                {joinMeta([containerName(file.container), videoStream && codecName(videoStream.codec), codecName(audios.find((a) => a.index === choice.audio)?.codec)])}
              </p>
            )}
            <div className={s.failureActions}>
              {failure.kind !== "unsupported" ? (
                <Button
                  variant="primary"
                  onClick={startAgain}
                  autoFocus
                >
                  {t("common.retry")}
                </Button>
              ) : choice.quality !== "480" ? (
                <Button variant="primary" onClick={() => restart({ quality: "480", forceTranscode: true })} autoFocus>
                  {t("player.tryLowerQuality")}
                </Button>
              ) : null}
              <Button variant="secondary" onClick={onBack}>
                {t("common.back")}
              </Button>
            </div>
            {failure.detail && (
              <>
                <button type="button" className={s.detailsToggle} aria-expanded={showDetails} onClick={() => setShowDetails((v) => !v)}>
                  {t("player.details")}
                </button>
                {showDetails && <p className={s.failureDetail}>{failure.detail}</p>}
              </>
            )}
          </div>
        )}
        {ended && next && !promptCancelled && (
          <NextEpisodePrompt
            episode={next}
            label={nextLabel}
            autoplayNext={userPreferences.data?.autoplayNext ?? false}
            queue={inQueue}
            onPlay={goNext}
            onCancel={() => setPromptCancelled(true)}
          />
        )}
      </div>
    </PortalContainer.Provider>
  );
}
