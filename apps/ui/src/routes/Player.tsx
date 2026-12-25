import type { ItemDetail, PlaybackInfo, PlaybackRequest, SessionInfo } from "@truckbed/api-client";
import { ArrowLeft, Cast, Info } from "lucide-react";
import { useEffect, useEffectEvent, useRef, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { useLocation, useNavigate, useSearchParams } from "react-router";
import { isApiError } from "@/api/client";
import { flushReports, reportProgress, sessionInfo, startPlayback, stopPlayback, useRefreshAfterPlayback, type PlayerMessage, type SessionFate } from "@/api/playback";
import { usePlayerEvents } from "@/api/playerEvents";
import { usePlaylist } from "@/api/playlists";
import { useItemToPlay, usePreferences } from "@/api/queries";
import { useNextEpisode, useSeriesTrackPreferences, useSaveSeriesTrackPreferences } from "@/api/seriesPlayback";
import { NextEpisodePrompt } from "@/components/NextEpisodePrompt";
import { pickAudioTrack, pickSubtitleTrack, toAudioPreference, toSubtitlePreference, type SeriesTrackPreferences } from "@/lib/seriesPlayback";
import { IconButton } from "@/components/Button";
import { PlaybackInfoOverlay } from "@/components/PlaybackInfoOverlay";
import { PlayerFailure } from "@/components/PlayerFailure";
import { AudioMenu, QualityMenu, SubtitlesMenu } from "@/components/PlayerMenus";
import { PlayerNotices } from "@/components/PlayerNotices";
import { handlePlayerKey, PlayerControls, togglePlay, type PlayerKeyActions } from "@/components/PlayerControls";
import { PortalContainer } from "@/components/portal";
import { ErrorState, NotFound } from "@/components/States";
import { cx } from "@/lib/cx";
import { codecName, containerName, episodeLabel, joinMeta } from "@/lib/format";
import { usePageTitle } from "@/lib/pageTitle";
import { queueMessages } from "@/lib/playerMessages";
import { useUser } from "@/lib/session";
import { isSingleKey, useShortcutsEnabled } from "@/lib/shortcuts";
import { arrowDir, closeOverlay, moveFocus } from "@/lib/spatialNav";
import { isTv } from "@/lib/tv";
import { bestVersion } from "@/lib/versions";
import { platform } from "@/platform";
import { detectCapabilities, screenHeight } from "@/platform/capabilities";
import type { PlayerEvent, PlayerLevel } from "@/player";
import { bestLevelAtMost, levelCap, playbackState, QUALITIES, reportIsNews, reportsAtStart, type PlaybackFailure, type QualityId, type SentReport } from "@/player/decisions";
import { burnsIn, engineSubtitles, mediaMetadata, withToken } from "@/player/source";
import { StallWatch } from "@/player/stalls";
import { RECONNECT_ATTEMPTS, useReconnect } from "@/player/useReconnect";
import { useCastAvailable, usePlayerEngine } from "@/player/useEngine";
import { PlayerScreen, PlayerWaiting } from "./PlayerWaiting";
import s from "./Player.module.css";

/**
 * The position and state are reported this often, paused or not (plus on play, pause, seek,
 * end and page hide): the reports are also what keeps a direct-play session alive, and any
 * session while it is paused. A finished title's playback is ended instead (`titleFinished`).
 */
const REPORT_EVERY_MS = 10_000;

/** The engine events the player screen acts on. */
const ENGINE_EVENTS = ["ready", "pause", "play", "seeked", "seeking", "ended", "error"] as const satisfies readonly PlayerEvent[];

/** Burned-in subtitle timing restarts the stream this long after the last step. */
const OFFSET_SETTLE_MS = 800;

/** The controls hide this long after the last input while playing (DESIGN.md §8). */
const HIDE_CONTROLS_MS = 3000;

const NO_LEVELS: readonly PlayerLevel[] = [];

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

export default function Player({ id }: { id: number }) {
  const navigate = useNavigate();
  const item = useItemToPlay(id);
  // "default" is the first page of this visit (React Router): a /play link opened from
  // outside has nothing in the app to go back to, whatever the tab's history holds.
  const { key } = useLocation();
  const back = () => {
    if (key !== "default") void navigate(-1);
    else void navigate(`/item/${id}`, { replace: true });
  };
  if (item.error && !item.data)
    return (
      <PlayerScreen onBack={back}>
        {isApiError(item.error, 404) ? <NotFound /> : <ErrorState error={item.error} onRetry={() => void item.refetch()} page />}
      </PlayerScreen>
    );
  if (!item.data) return <PlayerWaiting onBack={back} />;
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
  if (series && prefs.isPending) return <PlayerWaiting heading={item.kind === "episode" ? series.title : item.title} onBack={onBack} />;
  return <PlayerView item={item} onBack={onBack} initialPreferences={prefs.data?.preferences ?? null} />;
}

/** How often the player asks the server which renditions it can't encode in time. */
const SPEED_CHECK_MS = 3000;

function PlayerView({ item, onBack, initialPreferences }: { item: ItemDetail; onBack: () => void; initialPreferences: SeriesTrackPreferences | null }) {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const videoRef = useRef<HTMLVideoElement>(null);
  /** The engine (`@/player`): the browser's, or a shell's native player, and what it plays. */
  const { player, stream } = usePlayerEngine(videoRef);
  const [root, setRoot] = useState<HTMLDivElement | null>(null);
  const { levels, height: levelHeight } = stream;
  /** Renditions to choose between: a single one is nothing to switch to. */
  const ladder = levels.length > 1 ? levels : NO_LEVELS;
  const [session, setSession] = useState<SessionInfo | null>(null);
  /** How fast the server converts the rendition that's playing, once it has measured it. */
  const encoderSpeed = session?.renditions.find((r) => r.height === levelHeight)?.speed;
  const [showPlaybackInfo, setShowPlaybackInfo] = useState(false);
  const sessionRef = useRef<string | null>(null);
  /** The height cap the current session was started with (a quality pick), if any. */
  const sessionCap = useRef<{ id: string | null; maxHeight: number | null }>({ id: null, maxHeight: null });
  /** The last report sent (`state: null`: none yet, the position is where the stream started), so events that change nothing don't send it again. */
  const lastSent = useRef<SentReport>({ positionMs: -1, state: null });
  /** The last report sent, of this stream or one before it, said paused (`reportsAtStart`). */
  const saidPaused = useRef(false);
  /** The engine has the current stream's start position: before that its position says nothing. */
  const streamReady = useRef(false);
  /** A playback request is out: the session id is about to change. */
  const starting = useRef(false);
  /** Where the viewer went (ms) while that request was out: the new stream starts there. */
  const soughtMs = useRef<number | null>(null);
  /** The session that has ended, once acted on (`sessionGone`, `titleFinished`). */
  const goneSession = useRef<string | null>(null);
  /** The session ended here because its title had finished: nothing more is said of it. */
  const finishedSession = useRef<string | null>(null);
  /** That session ended while paused or finished: the next play carries on in a new one. */
  const carryOnAtPlay = useRef<string | null>(null);
  const pendingSeek = useRef(0);
  const triedTranscode = useRef(false);
  /** `pointer`: a mouse or a pen. */
  const lastInput = useRef<"pointer" | "touch" | "key">("pointer");
  /**
   * When the controls' `HIDE_CONTROLS_MS` started (`performance.now()`): the last input, or what
   * else starts them. Outside state, because a mouse on the move writes it by the hundred.
   */
  const activeAt = useRef(0);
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
  const [failure, setFailure] = useState<PlaybackFailure | null>(null);
  const [ended, setEnded] = useState(false);
  const [idle, setIdle] = useState(false);
  const [attempt, setAttempt] = useState(0);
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

  /** Restart the stream at the current position with new choices. */
  const restart = (patch: Partial<Choice>) => {
    resume();
    setChoice((c) => ({ ...c, ...patch }));
  };

  /**
   * Before a restart: pick up where playback is now, and drop the last failure. An engine without
   * a stream is at 0:00 as well, so that counts as a position only once it was reported.
   */
  const resume = () => {
    const atStart = lastSent.current.state !== null && lastSent.current.positionMs === 0;
    if (player && (player.currentTime > 0 || atStart)) setStartAt(player.currentTime * 1000);
    setFailure(null);
  };

  /** Start the stream again where playback is, as it was chosen. */
  const startAgain = () => {
    resume();
    setAttempt((a) => a + 1);
  };

  const connection = useReconnect({ player, failure: failure !== null, onFailure: setFailure, startAgain });
  const startFailed = useEffectEvent((e: unknown) => connection.startFailed(e));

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
    soughtMs.current = null;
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
      const from = soughtMs.current ?? startAt;
      setStartAt(from);
      pendingSeek.current = from;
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
        startSec: from / 1000,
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
      // A session that has ended has nothing to say. The engine needs the manifest first; the
      // next check catches it.
      if (goneSession.current === id) return;
      if (player.level !== -1 || player.levels.length === 0 || document.visibilityState === "hidden") return;
      void sessionInfo(id).then((s) => {
        if (!s || sessionRef.current !== id) return;
        setSession(s);
        player.setLevelCap(levelCap(player.levels, s.renditions));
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
    const best = bestLevelAtMost(levels, cap);
    if (best !== -1 && player.level === -1) player.setLevel(best);
  }, [player, levels, info?.sessionId]);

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
  // is, so the server decides again with fresh capabilities. A finished title has no stream to
  // restart: its next play asks with the fresh ones.
  const onCapabilities = useEffectEvent(() => {
    if (finishedSession.current === null || finishedSession.current !== sessionRef.current) startAgain();
  });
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
    if (fate === "stopped" || fate === "paused_timeout") {
      player?.pause();
      connection.clear();
      setFailure(fate === "stopped" ? { kind: "stopped", message } : { kind: "pausedTimeout" });
      return;
    }
    // Retry and the reconnect attempts start a session themselves.
    if (failure || connection.reconnect !== null) return;
    if (!player) return;
    if (player.paused || player.ended) carryOnAtPlay.current = id;
    else startAgain();
  });

  /**
   * The server has the last report of session `id`, whose title has played to its end: the
   * playback ends here, so a page left open on the last frame holds no conversion. The next play,
   * or a seek back from the end, carries on in a new one. Played again meanwhile, it goes on.
   */
  const titleFinished = useEffectEvent((id: string) => {
    if (id !== sessionRef.current || starting.current || !player?.ended) return;
    finishedSession.current = id;
    goneSession.current = id;
    carryOnAtPlay.current = id;
    connection.clear();
    stopPlayback(id);
  });

  /**
   * Playing again after the session ended while paused or finished: this is when the new one
   * starts, where the engine is (0:00 for a finished title played again). `fromEnd`: the viewer
   * went back from the end, which plays on, though the engine may say `paused`.
   */
  const carryOn = ({ fromEnd = false } = {}) => {
    if (!carryOnAtPlay.current || !player || player.ended || (player.paused && !fromEnd)) return;
    const current = carryOnAtPlay.current === sessionRef.current && !starting.current;
    carryOnAtPlay.current = null;
    if (!current) return;
    startAgain();
    setStartAt(player.currentTime * 1000);
  };

  /**
   * Tells the server where the player is and what it's doing. `always`: the timer's reports and
   * a change of state go out even at an unchanged position; other callers skip a report that
   * says nothing new. A finished title is reported at its full length, by the timer again until
   * the server has it, and then its playback ends.
   */
  const report = useEffectEvent(({ always = false, keepalive = false } = {}) => {
    const p = player;
    const sessionId = sessionRef.current;
    // Before the stream is ready the engine's position isn't the playback's: sending it could
    // replace the position to resume at.
    if (!p || !streamReady.current || (sessionId && finishedSession.current === sessionId)) return;
    const duration = durationMs ?? (p.duration ? Math.round(p.duration * 1000) : null);
    const finished = p.ended;
    const positionMs = finished && duration ? duration : Math.round(p.currentTime * 1000);
    if (positionMs <= 0 && !reportsAtStart(p, saidPaused.current)) return;
    const state = playbackState(p);
    if (!always && !reportIsNews(lastSent.current, positionMs, state)) return;
    lastSent.current = { positionMs, state };
    saidPaused.current = state === "paused";
    void reportProgress(item.id, { positionMs, durationMs: duration, sessionId, state }, keepalive).then((answer) => {
      if (answer.messages.length) setMessages((queue) => queueMessages(queue, answer.messages));
      if (!sessionId) return;
      if (answer.fate !== "live") sessionGone(sessionId, answer.fate, answer.stopMessage);
      else if (finished && answer.received) titleFinished(sessionId);
    });
  });

  // A message for the viewer is waiting on the server: report now, and it comes with the answer.
  const { stopping, messages: messagesWaiting } = usePlayerEvents(user.id);
  useEffect(() => {
    if (messagesWaiting) report({ always: true });
  }, [messagesWaiting]);

  const refreshAfterPlayback = useRefreshAfterPlayback();
  const refreshTitles = useEffectEvent(() => refreshAfterPlayback(item.id));
  const sendWaiting = useEffectEvent(() => flushReports(item.id));
  /** Ends the playback as the player closes, unless its title finished and it has ended. */
  const endPlayback = useEffectEvent(() => {
    if (finishedSession.current !== sessionRef.current) stopPlayback(sessionRef.current);
  });

  // Periodic reports, plus a final one when the page is hidden or the player unmounts. The
  // session ends with the player; a page that comes back from the browser's page cache
  // learns so from its next report and carries on in a new one.
  useEffect(() => {
    const timer = window.setInterval(() => report({ always: true }), REPORT_EVERY_MS);
    const onPageHide = () => {
      report({ keepalive: true });
      sendWaiting();
      endPlayback();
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
      endPlayback();
      // An answer that comes later has nothing left to act on.
      sessionRef.current = null;
      refreshTitles();
    };
  }, []);

  // Show the chosen subtitle the engine draws (WebVTT, or its own format), at the chosen timing.
  const showKey = subtitleTrack && !burnKey && (subtitleTrack.nativeUrl || subtitleTrack.format === "text") ? subtitleTrack.key : null;
  useEffect(() => player?.setSubtitle(showKey), [player, showKey]);
  useEffect(() => player?.setSubtitleOffset?.(subtitleOffsetMs), [player, subtitleOffsetMs]);
  // Timing works for burned-in subtitles (the server) and for engines that can shift theirs.
  const canTime = Boolean(burnKey) || player?.setSubtitleOffset !== undefined;

  // A native engine lifts its subtitles clear of the controls while they show.
  const controlsVisible = !idle && !failure;
  useEffect(() => player?.setControlsVisible?.(controlsVisible), [player, controlsVisible]);

  // Subtitle timing for burn-in: the server redraws the stream, so restart once the user
  // stops stepping rather than on every step.
  const settleOffset = useEffectEvent(() => {
    resume();
    setBurnOffsetMs(subtitleOffsetMs);
  });
  useEffect(() => {
    if (!burnKey || subtitleOffsetMs === burnOffsetMs) return;
    const timer = window.setTimeout(settleOffset, OFFSET_SETTLE_MS);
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
        // After a seek back from the end an engine may play on without a `play` event.
        carryOn();
        break;
      case "seeking":
        if (starting.current && player) soughtMs.current = player.currentTime * 1000;
        // Seeking back from the end dismisses the next-episode prompt and plays on.
        if (player && player.currentTime < player.duration - 0.5) {
          setEnded(false);
          if (ended) carryOn({ fromEnd: true });
        }
        break;
      case "ended":
        setEnded(true);
        setIdle(false);
        report();
        break;
      case "error": {
        const e = player?.error;
        if (!e) return;
        if (e.code === "engine-missing") {
          connection.clear();
          setFailure({ kind: "outdated", detail: e.detail });
        } else if (goneSession.current !== null && goneSession.current === sessionRef.current && (e.kind === "network" || starting.current)) {
          // The stream of a session that has ended gives nothing more. The next play starts a new
          // one, or that is under way.
        } else if (e.kind === "network") connection.connectionLost(e.detail);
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

  /** Input (not a finger's, which has its tap): the controls show, for `HIDE_CONTROLS_MS` from here. */
  const showControls = () => {
    activeAt.current = performance.now();
    // Already `false` while they show, which React ignores: a move of the mouse renders nothing.
    setIdle(false);
  };

  // Esc (or a TV remote's Back) dismisses a message, then goes back; in full screen the
  // browser leaves full screen first, and open menus close themselves. Other keys:
  // `handlePlayerKey`.
  const messageShowing = messages.length > 0;
  const singleKeys = useShortcutsEnabled();
  const onKey = useEffectEvent((e: KeyboardEvent) => {
    lastInput.current = "key";
    showControls();
    if (e.defaultPrevented) return;
    // The viewer turned them off (DESIGN.md §10): these keys do nothing here either.
    if (!singleKeys && isSingleKey(e)) return;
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
    if (dpad(e, root)) {
      e.preventDefault();
      return;
    }
    if (handlePlayerKey(e, player, root, keyActions)) e.preventDefault();
  });
  useEffect(() => {
    const listener = (e: KeyboardEvent) => onKey(e);
    window.addEventListener("keydown", listener);
    return () => window.removeEventListener("keydown", listener);
  }, []);

  // Hide the controls after 3 s without input while playing (DESIGN.md §8). Keyboard and
  // remote focus keeps them up; focus left behind by a mouse click doesn't.
  const hideControls = () => {
    if (!player || player.paused) return;
    const active = document.activeElement as HTMLElement | null;
    if (active && root && active !== root && root.contains(active)) {
      // On a TV the controls hide with focus on the player, so Left/Right seek again.
      if (isTv()) root.focus({ preventScroll: true });
      else if (lastInput.current !== "key") active.blur();
    }
    setIdle(true);
  };
  const hideWhenIdle = useEffectEvent(hideControls);
  // The 3 s also start when the controls appear, when a menu closes or an error is gone, and at
  // every `play`: while paused or starting up there is nothing to hide them for.
  const failed = failure !== null;
  useEffect(() => {
    if (!player || idle || menuOpen || failed) return;
    let timer: number | undefined;
    // Input meanwhile only moves `activeAt`: what is left of its 3 s is waited for here.
    const check = () => {
      const left = activeAt.current + HIDE_CONTROLS_MS - performance.now();
      if (left > 0) timer = window.setTimeout(check, left);
      else hideWhenIdle();
    };
    const start = () => {
      window.clearTimeout(timer);
      activeAt.current = performance.now();
      check();
    };
    start();
    const offPlay = player.on("play", start);
    return () => {
      offPlay();
      window.clearTimeout(timer);
    };
  }, [player, idle, menuOpen, failed]);

  // A finger on the picture shows the controls, or hides them; playing and pausing is the
  // button's. A mouse or pen moves over the picture, so its click has a use of its own.
  const onPictureClick = () => {
    if (lastInput.current !== "touch") togglePlay(player);
    else if (idle) setIdle(false);
    else hideControls();
  };

  const topBar = (
    <div className={s.top}>
      <IconButton icon={ArrowLeft} label={t("common.back")} onClick={onBack} variant="overlay" size="lg" />
      <div className={s.titles}>
        <h1 className={s.title}>{heading}</h1>
        {subheading && <span className={s.subtitle}>{subheading}</span>}
      </div>
      {castAvailable && (
        <IconButton icon={Cast} label={t("player.cast")} onClick={() => player?.cast?.prompt()} variant="overlay" size="lg" />
      )}
      <IconButton icon={Info} label={t("player.playbackInfo")} pressed={showPlaybackInfo} onClick={() => setShowPlaybackInfo((v) => !v)} variant="overlay" size="lg" aria-keyshortcuts={singleKeys ? "I" : undefined} />
    </div>
  );

  const subtitlesMenu = (trigger: ReactNode) => (
    <SubtitlesMenu
      trigger={trigger}
      onOpenChange={setMenuOpen}
      tracks={info?.subtitles ?? []}
      subtitle={choice.subtitle}
      burn={choice.burn}
      onSelect={selectSubtitle}
      canTime={canTime}
      offsetMs={subtitleOffsetMs}
      onOffsetChange={setSubtitleOffsetMs}
    />
  );
  const audioMenu = (trigger: ReactNode) => (
    <AudioMenu trigger={trigger} onOpenChange={setMenuOpen} audios={audios} value={choice.audio} onSelect={selectAudio} />
  );
  const qualityMenu = (trigger: ReactNode) => (
    <QualityMenu
      trigger={trigger}
      onOpenChange={setMenuOpen}
      ladder={ladder}
      level={stream.level}
      quality={choice.quality}
      levelHeight={levelHeight}
      info={info}
      sourceHeight={videoStream?.height}
      onLevel={(index) => player?.setLevel(index)}
      onRestart={(quality) => restart({ quality })}
    />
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
        ref={setRoot}
        className={cx(s.player, idle && s.idle, underPage && s.underPage)}
        // Over video: dark whatever the theme (styles/themes.css).
        data-on-media=""
        // Its keys are its own (see `dpad`); the app's remote navigation stays out.
        data-nav-manual=""
        tabIndex={-1}
        // Not for a finger: its tap shows the controls as it ends (`onPictureClick`). Shown as it
        // begins, they'd be under the finger in time to take the click that follows.
        onPointerMove={(e) => {
          if (e.pointerType !== "touch") showControls();
        }}
        onPointerDown={(e) => {
          lastInput.current = e.pointerType === "touch" ? "touch" : "pointer";
          if (e.pointerType !== "touch") showControls();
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
          onClick={onPictureClick}
          onDoubleClick={() => {
            if (lastInput.current !== "touch") platform.fullscreen.toggle(root);
          }}
        />
        {topBar}
        <PlayerNotices stopping={stopping} messages={messages} onDismiss={dismissMessage} />
        {!failure && (
          <PlayerControls
            hidden={idle}
            player={player}
            root={root}
            durationMs={durationMs}
            chapters={info?.chapters ?? file.chapters ?? []}
            subtitlesOn={Boolean(choice.subtitle)}
            reconnecting={connection.reconnect && !failure ? { attempt: connection.reconnect, total: RECONNECT_ATTEMPTS } : null}
            subtitlesMenu={subtitlesMenu}
            audioMenu={audioMenu}
            qualityMenu={qualityMenu}
            next={next ? { label: nextLabel, onPlay: goNext, highlight: ended, queue: inQueue } : null}
          />
        )}
        {showPlaybackInfo && info && player && (
          <PlaybackInfoOverlay
            player={player}
            info={info}
            file={file}
            videoStream={videoStream}
            engine={stream.engine}
            levels={levels}
            levelHeight={levelHeight}
            encoderSpeed={encoderSpeed}
          />
        )}
        {failure && (
          <PlayerFailure
            failure={failure}
            media={joinMeta([containerName(file.container), videoStream && codecName(videoStream.codec), codecName(audios.find((a) => a.index === choice.audio)?.codec)])}
            canTryLower={choice.quality !== "480"}
            onRetry={startAgain}
            onTryLower={() => restart({ quality: "480", forceTranscode: true })}
            onBack={onBack}
          />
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
