import type { ItemDetail, MediaStream, PlaybackInfo, PlaybackRequest, SessionInfo, SubtitleTrack } from "@nitrate/api-client";
import { ArrowLeft, Info } from "lucide-react";
import { useEffect, useRef, useState, type ReactElement, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { useNavigate, useSearchParams } from "react-router";
import { reportProgress, sessionInfo, startPlayback, stopPlayback } from "@/api/playback";
import { useChildren, useItem } from "@/api/queries";
import { Button, IconButton } from "@/components/Button";
import { Menu, MenuLabel, MenuRadioGroup, MenuRadioItem, MenuSeparator } from "@/components/Menu";
import { handlePlayerKey, PlayerControls, toggleFullscreen } from "@/components/PlayerControls";
import { PortalContainer } from "@/components/portal";
import { ErrorState } from "@/components/States";
import { i18n } from "@/i18n";
import { detectCapabilities, prefersNativeHls, screenHeight } from "@/lib/capabilities";
import { errorDetail } from "@/lib/errors";
import { channelsLabel, codecName, containerName, episodeLabel, formatBitrate, formatBytes, joinMeta, languageName } from "@/lib/format";
import { usePageTitle } from "@/lib/pageTitle";
import { bestVersion } from "@/lib/versions";
import s from "./Player.module.css";

/** Progress is reported this often while playing (plus on pause, seek, end and page hide). */
const REPORT_EVERY_MS = 10_000;

/** Quality caps offered in the menu. `auto`: the best this browser plays. */
const QUALITIES = [
  { id: "auto", maxHeight: null, maxBitrate: null },
  { id: "1080", maxHeight: 1080, maxBitrate: 8_000_000 },
  { id: "720", maxHeight: 720, maxBitrate: 4_000_000 },
  { id: "480", maxHeight: 480, maxBitrate: 2_000_000 },
  { id: "360", maxHeight: 360, maxBitrate: 1_000_000 },
] as const;
type QualityId = (typeof QUALITIES)[number]["id"];

/** What the viewer picked. Audio, quality and burned-in subtitles shape the stream: changing them starts a new session. */
type Choice = {
  audio: number | null;
  quality: QualityId;
  subtitle: string | null;
  /** Draw the subtitle into the picture (always the case for image subtitles). */
  burn: boolean;
  forceTranscode: boolean;
};

type Failure = { kind: "unsupported" | "network" | "server"; detail?: string };

export default function Player({ id }: { id: number }) {
  const navigate = useNavigate();
  const item = useItem(id);
  const back = () => {
    if (window.history.length > 1) void navigate(-1);
    else void navigate(`/item/${id}`, { replace: true });
  };
  if (item.error && !item.data)
    return (
      <div className={s.message}>
        <ErrorState error={item.error} onRetry={() => void item.refetch()} page />
      </div>
    );
  if (!item.data) return <div className={s.player} />;
  return <PlayerView item={item.data} onBack={back} />;
}

function useNextEpisode(item: ItemDetail) {
  const season = item.kind === "episode" ? item.parents.find((p) => p.kind === "season") : undefined;
  const list = useChildren(season?.id).data ?? [];
  const idx = list.findIndex((e) => e.id === item.id);
  return idx >= 0 ? (list[idx + 1] ?? null) : null;
}

/** The part of hls.js used outside the loader (it's fetched on demand). */
type HlsInstance = {
  destroy(): void;
  levels: { height: number; bitrate: number }[];
  currentLevel: number;
  autoLevelCapping: number;
  autoLevelEnabled: boolean;
};

/** How often the player asks the server which renditions it can't encode in time. */
const SPEED_CHECK_MS = 3000;

function subtitleLabel(track: SubtitleTrack): string {
  const name = languageName(track.language);
  const base = track.title && track.title !== name ? `${name} – ${track.title}` : name;
  const tags = joinMeta([
    track.isForced && i18n.t("player.forced"),
    track.isHearingImpaired && i18n.t("tech.sdh"),
    track.format === "image" && i18n.t("player.imageSubtitle"),
  ]);
  return tags ? `${base} (${tags})` : base;
}

function audioLabel(stream: MediaStream): string {
  const channels = channelsLabel(stream);
  // Files often name the track "Stereo" or "5.1": don't print that twice.
  const title = stream.title && stream.title !== channels && stream.title !== languageName(stream.language) ? stream.title : null;
  return joinMeta([languageName(stream.language), codecName(stream.codec), channels, title]);
}

/** Plain-language "how this is playing", for the settings menu (the full overlay is D4). */
function modeText(info: PlaybackInfo): string {
  if (info.mode === "direct") return i18n.t("player.modeDirect");
  if (info.mode === "remux") return i18n.t("player.modeRemux");
  return info.encoder && info.encoder !== "software" ? i18n.t("player.modeTranscodeGpu") : i18n.t("player.modeTranscodeCpu");
}

function PlayerView({ item, onBack }: { item: ItemDetail; onBack: () => void }) {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const videoRef = useRef<HTMLVideoElement | null>(null);
  const rootRef = useRef<HTMLDivElement>(null);
  const [root, setRoot] = useState<HTMLDivElement | null>(null);
  const hlsRef = useRef<HlsInstance | null>(null);
  /** Height of the rendition hls.js is playing (ABR). */
  const [levelHeight, setLevelHeight] = useState<number | null>(null);
  const [levels, setLevels] = useState<{ height: number; bitrate: number }[]>([]);
  const [session, setSession] = useState<SessionInfo | null>(null);
  const [showPlaybackInfo, setShowPlaybackInfo] = useState(false);
  const [stats, setStats] = useState({ buffered: 0, dropped: 0, decoded: 0 });
  const sessionRef = useRef<string | null>(null);
  const lastSent = useRef(-1);
  const pendingSeek = useRef(0);
  const triedTranscode = useRef(false);
  const lastInput = useRef<"pointer" | "key">("pointer");
  const [params] = useSearchParams();
  const next = useNextEpisode(item);

  // `?file=` picks a version (details page "Play ▾"); otherwise the best for this device.
  const wantedFile = Number(params.get("file"));
  const file = item.files.find((f) => f.id === wantedFile) ?? bestVersion(item.files);
  const audios = file?.streams.filter((x) => x.kind === "audio") ?? [];
  const defaultAudio = audios.find((x) => x.isDefault) ?? audios[0];
  const tParam = params.get("t");
  const initialMs = tParam !== null && !Number.isNaN(Number(tParam)) ? Number(tParam) * 1000 : item.userData.played ? 0 : item.userData.positionMs;
  const durationMs = file?.durationMs ?? item.runtimeMs ?? null;

  const [choice, setChoice] = useState<Choice>({
    audio: defaultAudio?.index ?? null,
    quality: "auto",
    subtitle: null,
    burn: false,
    forceTranscode: false,
  });
  const [startAt, setStartAt] = useState(initialMs);
  const [info, setInfo] = useState<PlaybackInfo | null>(null);
  const [failure, setFailure] = useState<Failure | null>(null);
  const [ended, setEnded] = useState(false);
  const [idle, setIdle] = useState(false);
  const [attempt, setAttempt] = useState(0);
  const [menuOpen, setMenuOpen] = useState(false);

  const season = item.parents.find((p) => p.kind === "season");
  const series = item.parents.find((p) => p.kind === "series");
  const heading = item.kind === "episode" && series ? series.title : item.title;
  const subheading =
    item.kind === "episode" ? joinMeta([episodeLabel(season?.indexNumber, item.indexNumber, item.indexNumberEnd), item.title]) : item.year ? String(item.year) : "";
  usePageTitle(heading);

  const subtitleTrack = info?.subtitles.find((x) => x.key === choice.subtitle) ?? null;
  const burnKey = subtitleTrack && (subtitleTrack.format === "image" || choice.burn) ? subtitleTrack.key : null;

  // Start (or restart) a playback session whenever something that shapes the stream changes.
  useEffect(() => {
    const video = videoRef.current;
    if (!file || !video) return;
    let cancelled = false;
    const quality = QUALITIES.find((q) => q.id === choice.quality) ?? QUALITIES[0];
    const body: PlaybackRequest = {
      fileId: file.id,
      startMs: Math.max(0, Math.round(startAt)),
      audioStreamIndex: choice.audio !== defaultAudio?.index ? choice.audio : null,
      burnSubtitle: burnKey,
      forceTranscode: choice.forceTranscode,
      preferredMaxHeight: screenHeight(),
      capabilities: { ...detectCapabilities(), maxHeight: quality.maxHeight, maxBitrate: quality.maxBitrate },
    };
    setFailure(null);
    void (async () => {
      let started: PlaybackInfo;
      try {
        started = await startPlayback(item.id, body);
      } catch (e) {
        if (!cancelled) setFailure({ kind: "server", detail: errorDetail(e) });
        return;
      }
      if (cancelled) {
        stopPlayback(started.sessionId);
        return;
      }
      stopPlayback(sessionRef.current);
      sessionRef.current = started.sessionId ?? null;
      hlsRef.current?.destroy();
      hlsRef.current = null;
      pendingSeek.current = startAt;
      setInfo(started);
      if (started.mode === "direct" || prefersNativeHls()) {
        video.src = started.url;
        return;
      }
      try {
        const { default: Hls } = await import("hls.js/light");
        if (cancelled) return;
        // startLevel -1: start on the rendition the bandwidth estimate allows, not the first
        // listed (the best, which may be a 4K transcode the server can't encode in realtime;
        // the encoder feedback below then keeps Auto off it).
        const hls = new Hls({ startPosition: startAt / 1000, startLevel: -1, maxBufferLength: 30, backBufferLength: 30 });
        hls.on(Hls.Events.ERROR, (_event, data) => {
          if (!data.fatal) return;
          setFailure({ kind: data.type === Hls.ErrorTypes.NETWORK_ERROR ? "network" : "unsupported", detail: data.details });
        });
        hls.on(Hls.Events.MANIFEST_PARSED, () => setLevels(hls.levels.map((l) => ({ height: l.height, bitrate: l.bitrate }))));
        hls.on(Hls.Events.LEVEL_SWITCHED, (_event, data) => setLevelHeight(hls.levels[data.level]?.height ?? null));
        hls.loadSource(started.url);
        hls.attachMedia(video);
        hlsRef.current = hls;
      } catch (e) {
        setFailure({ kind: "server", detail: errorDetail(e) });
      }
    })();
    return () => {
      cancelled = true;
    };
    // `startAt` is read when a restart happens; it doesn't cause one by itself.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [item.id, file?.id, choice.audio, choice.quality, choice.forceTranscode, burnKey, attempt]);

  // Encoder feedback (Phase 3): keep Auto off renditions the server can't encode in
  // realtime. hls.js picks by bandwidth only; this caps it below the slow ones.
  useEffect(() => {
    const id = info?.sessionId;
    if (!id) return;
    const check = () => {
      const hls = hlsRef.current;
      // hls.js needs its manifest first; the next check catches it.
      if (!hls || !hls.autoLevelEnabled || hls.levels.length === 0 || document.visibilityState === "hidden") return;
      void sessionInfo(id).then((s) => {
        if (!s || hlsRef.current !== hls) return;
        setSession(s);
        const slow = new Set(s.renditions.filter((r) => r.slow).map((r) => r.height));
        // hls.js orders levels by bitrate, lowest first: cap at the best one that keeps up.
        let cap = -1;
        hls.levels.forEach((l, i) => {
          if (!slow.has(l.height)) cap = i;
        });
        const next = slow.size === 0 || cap === hls.levels.length - 1 ? -1 : Math.max(0, cap);
        if (hls.autoLevelCapping !== next) hls.autoLevelCapping = next;
      });
    };
    // At once: speeds measured in earlier sessions already rule renditions out, so the
    // first level picked isn't a 4K tone-mapped encode that runs at 0.4x.
    check();
    const timer = window.setInterval(check, SPEED_CHECK_MS);
    return () => window.clearInterval(timer);
  }, [info?.sessionId]);

  // Playback information overlay (`I`): measurements from the video element itself.
  useEffect(() => {
    if (!showPlaybackInfo) return;
    const update = () => {
      const v = videoRef.current;
      if (!v) return;
      let buffered = 0;
      for (let i = 0; i < v.buffered.length; i++) {
        if (v.buffered.start(i) <= v.currentTime + 0.5) buffered = Math.max(buffered, v.buffered.end(i) - v.currentTime);
      }
      const q = v.getVideoPlaybackQuality?.();
      setStats({ buffered, dropped: q?.droppedVideoFrames ?? 0, decoded: q?.totalVideoFrames ?? 0 });
    };
    update();
    const timer = window.setInterval(update, 1000);
    return () => window.clearInterval(timer);
  }, [showPlaybackInfo]);

  // End the session when leaving the player.
  useEffect(
    () => () => {
      hlsRef.current?.destroy();
      stopPlayback(sessionRef.current);
    },
    [],
  );

  /** Restart the stream at the current position with new choices. */
  const restart = (patch: Partial<Choice>) => {
    const video = videoRef.current;
    if (video && video.currentTime > 0) setStartAt(video.currentTime * 1000);
    setChoice((c) => ({ ...c, ...patch }));
  };

  const report = (keepalive = false, atEnd = false) => {
    const video = videoRef.current;
    if (!video) return;
    const duration = durationMs ?? (Number.isFinite(video.duration) ? Math.round(video.duration * 1000) : null);
    const positionMs = atEnd && duration ? duration : Math.round(video.currentTime * 1000);
    if (positionMs <= 0 || Math.abs(positionMs - lastSent.current) < 1000) return;
    lastSent.current = positionMs;
    reportProgress(item.id, positionMs, duration, keepalive);
  };
  const reportRef = useRef(report);
  useEffect(() => {
    reportRef.current = report;
  });

  // Periodic reports, plus a final one when the page is hidden or the player unmounts.
  useEffect(() => {
    const timer = window.setInterval(() => {
      if (videoRef.current && !videoRef.current.paused) reportRef.current();
    }, REPORT_EVERY_MS);
    const onPageHide = () => {
      reportRef.current(true);
      stopPlayback(sessionRef.current);
      sessionRef.current = null;
    };
    const onVisibility = () => {
      if (document.visibilityState === "hidden") reportRef.current(true);
    };
    window.addEventListener("pagehide", onPageHide);
    document.addEventListener("visibilitychange", onVisibility);
    return () => {
      window.clearInterval(timer);
      window.removeEventListener("pagehide", onPageHide);
      document.removeEventListener("visibilitychange", onVisibility);
      reportRef.current(true);
    };
  }, []);

  // Esc (or a TV remote's Back) goes back; in full screen the browser leaves full screen
  // first, and open menus close themselves. Other keys: `handlePlayerKey`.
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
      if (e.key === "Escape" || e.key === "GoBack" || e.key === "BrowserBack") {
        if (showPlaybackInfo) {
          setShowPlaybackInfo(false);
          return;
        }
        if (document.fullscreenElement || menuOpen) return;
        e.preventDefault();
        onBack();
        return;
      }
      if (handlePlayerKey(e, videoRef.current, rootRef.current, () => rootRef.current?.querySelector<HTMLButtonElement>("[data-subtitles]")?.click()))
        e.preventDefault();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onBack, menuOpen, showPlaybackInfo]);

  // Hide the controls after 3 s without input while playing (DESIGN.md §8). Keyboard and
  // remote focus keeps them up; focus left behind by a mouse click doesn't.
  useEffect(() => {
    if (idle || menuOpen) return;
    const timer = window.setTimeout(() => {
      if (!videoRef.current || videoRef.current.paused) return;
      const active = document.activeElement as HTMLElement | null;
      if (lastInput.current === "pointer" && active && rootRef.current?.contains(active)) active.blur();
      setIdle(true);
    }, 3000);
    return () => window.clearTimeout(timer);
  }, [idle, menuOpen]);

  // Show the chosen text subtitle: one <track> per text subtitle, at most one showing.
  const showKey = subtitleTrack?.format === "text" && !burnKey ? subtitleTrack.key : null;
  useEffect(() => {
    const video = videoRef.current;
    if (!video) return;
    const apply = () => {
      for (const track of Array.from(video.textTracks)) track.mode = track.id === showKey ? "showing" : "disabled";
    };
    apply();
    video.textTracks.addEventListener("addtrack", apply);
    return () => video.textTracks.removeEventListener("addtrack", apply);
  }, [showKey, info]);

  /** The browser couldn't play what it got: try once more with server conversion. */
  const unsupported = (detail?: string) => {
    if (!triedTranscode.current && info?.mode !== "transcode") {
      triedTranscode.current = true;
      restart({ forceTranscode: true });
      return;
    }
    setFailure({ kind: "unsupported", detail });
  };

  const videoStream = file?.streams.find((x) => x.kind === "video");
  const goNext = () => {
    if (next) void navigate(`/play/${next.id}?t=0`, { replace: true });
  };

  const topBar = (
    <div className={s.top}>
      <IconButton icon={ArrowLeft} label={t("common.back")} onClick={onBack} variant="overlay" size="lg" />
      <div className={s.titles}>
        <span className={s.title}>{heading}</span>
        {subheading && <span className={s.subtitle}>{subheading}</span>}
      </div>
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
          const burn = how === "burn";
          const track = info?.subtitles.find((x) => x.key === key);
          const willBurn = Boolean(track && (track.format === "image" || burn));
          // The stream changes only when burn-in starts, stops or switches track.
          if (willBurn || burnKey) restart({ subtitle: key, burn });
          else setChoice((c) => ({ ...c, subtitle: key, burn }));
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
    </Menu>
  );

  const audioMenu = (trigger: ReactNode) => (
    <Menu trigger={trigger as ReactElement} side="top" label={t("player.audio")} onOpenChange={setMenuOpen}>
      <MenuLabel>{t("player.audio")}</MenuLabel>
      <MenuRadioGroup value={String(choice.audio ?? "")} onValueChange={(v) => restart({ audio: Number(v) })}>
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
        value={choice.quality === "auto" && hlsRef.current?.currentLevel === -1 ? "auto" : levels.length ? String(hlsRef.current?.currentLevel ?? -1) : choice.quality}
        onValueChange={(v) => {
          const hls = hlsRef.current;
          if (hls && levels.length) {
            // Renditions share one timeline: switch without restarting the session.
            hls.currentLevel = v === "auto" ? -1 : Number(v);
          } else restart({ quality: v as QualityId });
        }}
      >
        <MenuRadioItem value="auto">
          {levelHeight ? t("player.qualityAutoAt", { height: levelHeight }) : t("player.qualityAuto")}
        </MenuRadioItem>
        {levels.length
          ? [...levels].reverse().map((q) => {
              const index = levels.indexOf(q);
              return (
                <MenuRadioItem key={index} value={String(index)}>
                  {t("player.qualityLevel", { height: q.height, bitrate: formatBitrate(q.bitrate) })}
                </MenuRadioItem>
              );
            })
          : QUALITIES.filter((q) => q.id !== "auto").map((q) => (
              <MenuRadioItem key={q.id} value={q.id}>
                {t("player.qualityCap", { height: q.maxHeight })}
              </MenuRadioItem>
            ))}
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
        className={idle ? `${s.player} ${s.idle}` : s.player}
        onMouseMove={() => setIdle(false)}
        onPointerDown={() => {
          lastInput.current = "pointer";
          setIdle(false);
        }}
      >
        {/* Caption <track>s are added per session below; the rule can't see dynamic children. */}
        {/* eslint-disable-next-line jsx-a11y/media-has-caption */}
        <video
          ref={(el) => {
            // Keep the last element after unmount so the final progress report can read it.
            if (el) videoRef.current = el;
          }}
          className={s.video}
          autoPlay
          playsInline
          preload="auto"
          onLoadedMetadata={(e) => {
            const v = e.currentTarget;
            // Chromium may "play" a file whose video codec it lacks as audio only.
            if (videoStream && v.videoWidth === 0) {
              unsupported(t("player.noPicture"));
              return;
            }
            // hls.js seeks by itself (startPosition); direct play and native HLS need it here.
            if (!hlsRef.current && pendingSeek.current > 0) v.currentTime = pendingSeek.current / 1000;
            lastSent.current = pendingSeek.current;
          }}
          onClick={(e) => {
            const v = e.currentTarget;
            if (v.paused) void v.play().catch(() => {});
            else v.pause();
          }}
          onDoubleClick={() => toggleFullscreen(rootRef.current)}
          onPause={() => {
            setIdle(false);
            report();
          }}
          onPlay={() => setEnded(false)}
          onSeeked={() => report()}
          onEnded={() => {
            setEnded(true);
            setIdle(false);
            report(false, true);
          }}
          onError={(e) => {
            if (hlsRef.current) return; // hls.js reports its own errors
            const err = e.currentTarget.error;
            if (!err || !info) return;
            if (err.code === MediaError.MEDIA_ERR_NETWORK) setFailure({ kind: "network" });
            else unsupported(err.message || undefined);
          }}
        >
          {info?.subtitles
            .filter((x) => x.format === "text" && x.url)
            .map((x) => (
              <track key={`${info.sessionId ?? "direct"}-${x.key}`} id={x.key} kind="subtitles" src={x.url ?? undefined} srcLang={x.language ?? undefined} label={subtitleLabel(x)} />
            ))}
        </video>
        {topBar}
        {!failure && (
          <PlayerControls
            hidden={idle}
            videoRef={videoRef}
            rootRef={rootRef}
            durationMs={durationMs}
            subtitlesOn={Boolean(choice.subtitle)}
            subtitlesMenu={subtitlesMenu}
            audioMenu={audioMenu}
            qualityMenu={qualityMenu}
            next={next ? { label: joinMeta([episodeLabel(season?.indexNumber, next.indexNumber, next.indexNumberEnd), next.title]), onPlay: goNext, highlight: ended } : null}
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
              <dt>{t("player.infoPlaying")}</dt>
              <dd>{joinMeta([levelHeight ? `${levelHeight}p` : null, levels.find((l) => l.height === levelHeight) && formatBitrate(levels.find((l) => l.height === levelHeight)!.bitrate), info.encoder])}</dd>
              <dt>{t("player.infoBuffer")}</dt>
              <dd>{t("player.infoSeconds", { count: Math.round(stats.buffered) })}</dd>
              <dt>{t("player.infoFrames")}</dt>
              <dd>{t("player.infoDropped", { dropped: stats.dropped, decoded: stats.decoded })}</dd>
              {info.mode === "transcode" && session && (
                <>
                  <dt>{t("player.infoEncoderSpeed")}</dt>
                  <dd>{session.renditions.find((r) => r.height === levelHeight)?.speed?.toFixed(2) ?? t("common.unknown")}×</dd>
                </>
              )}
            </dl>
          </aside>
        )}
        {failure && (
          <div className={s.failure} role="alert">
            <h2 className={s.failureTitle}>
              {failure.kind === "unsupported" ? t("player.cantPlay") : failure.kind === "server" ? t("player.cantStart") : t("player.interrupted")}
            </h2>
            {failure.kind === "unsupported" && (
              <p className={s.failureBody}>
                {joinMeta([containerName(file.container), videoStream && codecName(videoStream.codec), codecName(audios.find((a) => a.index === choice.audio)?.codec)])}
              </p>
            )}
            <div className={s.failureActions}>
              {failure.kind !== "unsupported" ? (
                <Button
                  variant="primary"
                  onClick={() => {
                    const v = videoRef.current;
                    if (v && v.currentTime > 0) setStartAt(v.currentTime * 1000);
                    setAttempt((a) => a + 1);
                  }}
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
            {failure.detail && <p className={s.failureDetail}>{failure.detail}</p>}
          </div>
        )}
        {ended && next && (
          <div className={s.upNext}>
            <span className={s.upNextLabel}>{t("player.upNext")}</span>
            <strong>{joinMeta([episodeLabel(season?.indexNumber, next.indexNumber, next.indexNumberEnd), next.title])}</strong>
            <Button variant="primary" onClick={goNext} autoFocus>
              {t("player.playNext")}
            </Button>
          </div>
        )}
      </div>
    </PortalContainer.Provider>
  );
}