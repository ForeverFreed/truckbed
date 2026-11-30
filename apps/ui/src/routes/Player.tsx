import type { ItemDetail, ItemSummary, MediaStream, PlaybackInfo, PlaybackRequest, SubtitleTrack } from "@nitrate/api-client";
import { useEffect, useRef, useState, type ReactNode } from "react";
import { useLocation, useSearch } from "wouter";
import { handlePlayerKey, PlayerControls, toggleFullscreen, type MenuSection } from "../components/PlayerControls";
import { ErrorState, Loading } from "../components/States";
import { api, call, errorMessage, useApi } from "../lib/api";
import { detectCapabilities, screenHeight, prefersNativeHls } from "../lib/capabilities";
import { channelsLabel, codecName, containerName, episodeLabel, languageName } from "../lib/format";
import "../styles/player.css";

/** Progress is reported this often while playing (plus on pause, seek, end and page hide). */
const REPORT_EVERY_MS = 10_000;

/** Quality caps offered in the menu. `auto`: the best this browser plays. */
const QUALITIES = [
  { id: "auto", label: "Auto (best)", maxHeight: null, maxBitrate: null },
  { id: "1080", label: "1080p · 8 Mbps", maxHeight: 1080, maxBitrate: 8_000_000 },
  { id: "720", label: "720p · 4 Mbps", maxHeight: 720, maxBitrate: 4_000_000 },
  { id: "480", label: "480p · 2 Mbps", maxHeight: 480, maxBitrate: 2_000_000 },
  { id: "360", label: "360p · 1 Mbps", maxHeight: 360, maxBitrate: 1_000_000 },
] as const;
type QualityId = (typeof QUALITIES)[number]["id"];

/** What the viewer picked. Audio, quality and burned-in subtitles shape the stream: changing them starts a new session. */
type Choice = {
  audio: number | null;
  quality: QualityId;
  /** Subtitle key, or null for off. */
  subtitle: string | null;
  /** Draw the subtitle into the picture (always the case for image subtitles). */
  burn: boolean;
  forceTranscode: boolean;
};

const REASON_TEXT: Record<string, string> = {
  container_not_supported: "file type",
  video_codec_not_supported: "video format",
  video_bit_depth_not_supported: "10-bit video",
  hdr_not_supported: "HDR on an SDR screen",
  resolution_too_high: "quality limit",
  bitrate_too_high: "quality limit",
  audio_codec_not_supported: "audio format",
  too_many_audio_channels: "surround audio",
  audio_track_selected: "audio track",
  subtitle_burn_in: "burned-in subtitles",
  no_keyframe_index: "file not fully analysed yet",
  transcode_requested: "fallback after a playback error",
};

export default function Player({ id }: { id: number }) {
  const item = useApi((signal) => call(api.GET("/api/v1/items/{id}", { params: { path: { id } }, signal })), [id]);
  const [, navigate] = useLocation();
  const back = () => {
    if (window.history.length > 1) window.history.back();
    else navigate(`/item/${id}`, { replace: true });
  };

  if (item.error)
    return (
      <div className="player player-message">
        <ErrorState message={item.error} onRetry={item.reload} />
        <button type="button" className="btn btn-ghost" onClick={back}>
          Back
        </button>
      </div>
    );
  if (!item.data)
    return (
      <div className="player player-message">
        <Loading />
      </div>
    );
  return <PlayerView item={item.data} onBack={back} />;
}

function useNextEpisode(item: ItemDetail): ItemSummary | null {
  const season = item.kind === "episode" ? item.parents.find((p) => p.kind === "season") : undefined;
  const siblings = useApi(
    async (signal) =>
      season ? call(api.GET("/api/v1/items/{id}/children", { params: { path: { id: season.id } }, signal })) : [],
    [season?.id],
  );
  const list = siblings.data ?? [];
  const idx = list.findIndex((e) => e.id === item.id);
  return idx >= 0 ? (list[idx + 1] ?? null) : null;
}

/** The part of hls.js used outside the loader (it's fetched on demand). */
type HlsInstance = { destroy(): void };

function stopSession(sessionId: string | null | undefined) {
  if (!sessionId) return;
  void api
    .DELETE("/api/v1/playback/{session}", { params: { path: { session: sessionId } }, keepalive: true })
    .catch(() => {});
}

function subtitleLabel(t: SubtitleTrack): string {
  const name = t.language ? languageName(t.language) : "Unknown language";
  const parts = t.title && t.title !== name ? `${name} – ${t.title}` : name;
  const tags = [t.isForced && "forced", t.isHearingImpaired && "SDH", t.external && "file", t.format === "image" && "image"];
  const extra = tags.filter(Boolean).join(", ");
  return extra ? `${parts} (${extra})` : parts;
}

function audioLabel(s: MediaStream): string {
  const parts = [s.language ? languageName(s.language) : "Unknown language", codecName(s.codec), channelsLabel(s)];
  if (s.title) parts.push(s.title);
  return parts.filter(Boolean).join(" · ");
}

function modeText(info: PlaybackInfo): string {
  if (info.mode === "direct") return "Playing the original file.";
  const why = [...new Set(info.reasons.map((r) => REASON_TEXT[r] ?? r))].join(", ");
  const what =
    info.mode === "remux"
      ? "Repackaged by the server (video untouched)"
      : `Converted by the server${info.encoder ? ` on the ${info.encoder === "software" ? "CPU" : `GPU (${info.encoder.toUpperCase()})`}` : ""}`;
  return why ? `${what}. Why: ${why}.` : `${what}.`;
}

function PlayerView({ item, onBack }: { item: ItemDetail; onBack: () => void }) {
  const videoRef = useRef<HTMLVideoElement>(null);
  const rootRef = useRef<HTMLDivElement>(null);
  const hlsRef = useRef<HlsInstance | null>(null);
  const sessionRef = useRef<string | null>(null);
  const lastSent = useRef(-1);
  /** Position (ms) to resume at once a new source has loaded. */
  const pendingSeek = useRef(0);
  const triedTranscode = useRef(false);
  const search = useSearch();
  const [, navigate] = useLocation();
  const next = useNextEpisode(item);

  const file = item.files[0];
  const audios = file?.streams.filter((s) => s.kind === "audio") ?? [];
  const defaultAudio = audios.find((s) => s.isDefault) ?? audios[0];
  const t = new URLSearchParams(search).get("t");
  const initialMs =
    t !== null && !Number.isNaN(Number(t)) ? Number(t) * 1000 : item.userData.played ? 0 : item.userData.positionMs;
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
  const [failure, setFailure] = useState<{ kind: "unsupported" | "network" | "server"; detail?: string } | null>(null);
  const [ended, setEnded] = useState(false);
  const [idle, setIdle] = useState(false);
  const [menu, setMenu] = useState<MenuSection | null>(null);
  const [attempt, setAttempt] = useState(0);

  const subtitleTrack = info?.subtitles.find((s) => s.key === choice.subtitle) ?? null;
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
        started = await call(api.POST("/api/v1/items/{id}/playback", { params: { path: { id: item.id } }, body }));
      } catch (e) {
        if (!cancelled) setFailure({ kind: "server", detail: errorMessage(e) });
        return;
      }
      if (cancelled) {
        stopSession(started.sessionId);
        return;
      }
      stopSession(sessionRef.current);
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
        const hls = new Hls({ startPosition: startAt / 1000, maxBufferLength: 30, backBufferLength: 30 });
        hls.on(Hls.Events.ERROR, (_event, data) => {
          if (!data.fatal) return;
          setFailure({ kind: data.type === Hls.ErrorTypes.NETWORK_ERROR ? "network" : "unsupported", detail: data.details });
        });
        hls.loadSource(started.url);
        hls.attachMedia(video);
        hlsRef.current = hls;
      } catch (e) {
        setFailure({ kind: "server", detail: `Can't load the streaming engine: ${errorMessage(e)}` });
      }
    })();
    return () => {
      cancelled = true;
    };
    // `startAt` is read when a restart happens; it doesn't cause one by itself.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [item.id, file?.id, choice.audio, choice.quality, choice.forceTranscode, burnKey, attempt]);

  // End the session when leaving the player.
  useEffect(
    () => () => {
      hlsRef.current?.destroy();
      stopSession(sessionRef.current);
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
    void api
      .POST("/api/v1/items/{id}/progress", {
        params: { path: { id: item.id } },
        body: { positionMs, durationMs: duration },
        keepalive,
      })
      .catch(() => {});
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
    const onHide = () => reportRef.current(true);
    const onPageHide = () => {
      onHide();
      // Leaving the page (reload, close): end the server session too.
      stopSession(sessionRef.current);
      sessionRef.current = null;
    };
    const onVisibility = () => {
      if (document.visibilityState === "hidden") onHide();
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

  // Esc (or a TV remote's Back) closes the menu, then goes back; in full screen the browser
  // leaves full screen first. Other keys: see `handlePlayerKey`.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      setIdle(false);
      if (e.key === "Escape" || e.key === "GoBack" || e.key === "BrowserBack") {
        if (document.fullscreenElement) return;
        e.preventDefault();
        if (menu) setMenu(null);
        else onBack();
        return;
      }
      if (handlePlayerKey(e, videoRef.current, rootRef.current, () => setMenu("subtitles"))) e.preventDefault();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onBack, menu]);

  // Hide the overlay after a few seconds without pointer movement while playing.
  useEffect(() => {
    if (idle || menu) return;
    const timer = window.setTimeout(() => {
      if (videoRef.current && !videoRef.current.paused) setIdle(true);
    }, 3000);
    return () => window.clearTimeout(timer);
  }, [idle, menu]);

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

  const videoStream = file?.streams.find((s) => s.kind === "video");
  const audioStream = audios.find((s) => s.index === choice.audio);
  const season = item.parents.find((p) => p.kind === "season");
  const series = item.parents.find((p) => p.kind === "series");
  const heading = item.kind === "episode" && series ? series.title : item.title;
  const subheading =
    item.kind === "episode"
      ? `${episodeLabel(season?.indexNumber, item.indexNumber, item.indexNumberEnd)} · ${item.title}`
      : item.year
        ? String(item.year)
        : "";

  const goNext = () => {
    if (next) navigate(`/play/${next.id}?t=0`, { replace: true });
  };

  const overlay = (
    <div className="player-bar">
      <button type="button" className="btn btn-ghost player-back" onClick={onBack} aria-label="Back">
        ← Back
      </button>
      <div className="player-titles">
        <span className="player-title">{heading}</span>
        {subheading && <span className="player-sub">{subheading}</span>}
      </div>
    </div>
  );

  if (!file)
    return (
      <div className="player player-message">
        {overlay}
        <ErrorState title="Nothing to play" message="This item has no media file." />
      </div>
    );

  return (
    <div
      ref={rootRef}
      className={idle ? "player idle" : "player"}
      onMouseMove={() => setIdle(false)}
      onTouchStart={() => setIdle(false)}
    >
      <video
        ref={(el) => {
          // Keep the last element after unmount so the final progress report can read it.
          if (el) videoRef.current = el;
        }}
        className="player-video"
        autoPlay
        playsInline
        preload="auto"
        onLoadedMetadata={(e) => {
          const v = e.currentTarget;
          // Chromium may "play" a file whose video codec it lacks as audio only.
          if (videoStream && v.videoWidth === 0) {
            unsupported("No picture: the browser can't decode this video.");
            return;
          }
          // hls.js seeks by itself (startPosition); direct play and native HLS need it here.
          if (!hlsRef.current && pendingSeek.current > 0) v.currentTime = pendingSeek.current / 1000;
          lastSent.current = pendingSeek.current;
        }}
        onClick={(e) => {
          const v = e.currentTarget;
          if (menu) setMenu(null);
          else if (v.paused) void v.play().catch(() => {});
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
          .filter((s) => s.format === "text" && s.url)
          .map((s) => (
            <track
              key={`${info.sessionId ?? "direct"}-${s.key}`}
              id={s.key}
              kind="subtitles"
              src={s.url ?? undefined}
              srcLang={s.language ?? undefined}
              label={subtitleLabel(s)}
            />
          ))}
      </video>
      {overlay}
      {!failure && (
        <PlayerControls
          videoRef={videoRef}
          rootRef={rootRef}
          durationMs={durationMs}
          subtitlesOn={Boolean(choice.subtitle)}
          menu={menu}
          onMenu={setMenu}
          hasMenus={Boolean(info)}
          next={
            next
              ? {
                  label: `${episodeLabel(season?.indexNumber, next.indexNumber, next.indexNumberEnd)} · ${next.title}`,
                  onPlay: goNext,
                  highlight: ended,
                }
              : null
          }
        />
      )}
      {failure && (
        <div className="player-message player-failure">
          <div className="state" role="alert">
            {failure.kind === "unsupported" ? (
              <>
                <h2>This file can't be played here</h2>
                <p className="muted">
                  {[
                    file.container ? `Container: ${containerName(file.container)}` : null,
                    videoStream ? `Video: ${codecName(videoStream.codec)}${videoStream.profile ? ` (${videoStream.profile})` : ""}` : null,
                    audioStream ? `Audio: ${codecName(audioStream.codec)}` : null,
                  ]
                    .filter(Boolean)
                    .join(" · ")}
                </p>
                {failure.detail && <p className="muted small">{failure.detail}</p>}
              </>
            ) : failure.kind === "server" ? (
              <>
                <h2>The server couldn't start playback</h2>
                <p className="muted">{failure.detail}</p>
              </>
            ) : (
              <>
                <h2>Playback stopped</h2>
                <p className="muted">The connection to the server was interrupted.</p>
              </>
            )}
            <div className="actions">
              <button type="button" className="btn btn-primary" onClick={onBack} autoFocus>
                Back
              </button>
              {failure.kind !== "unsupported" && (
                <button
                  type="button"
                  className="btn btn-ghost"
                  onClick={() => {
                    const v = videoRef.current;
                    if (v && v.currentTime > 0) setStartAt(v.currentTime * 1000);
                    setAttempt((a) => a + 1);
                  }}
                >
                  Try again
                </button>
              )}
            </div>
          </div>
        </div>
      )}
      {menu && info && !failure && (
        <PlayerMenu
          section={menu}
          info={info}
          audios={audios}
          choice={choice}
          onClose={() => setMenu(null)}
          onAudio={(audio) => restart({ audio })}
          onQuality={(quality) => restart({ quality })}
          onSubtitle={(subtitle, burn) => {
            const track = info.subtitles.find((s) => s.key === subtitle);
            const willBurn = Boolean(track && (track.format === "image" || burn));
            // The stream changes only when burn-in starts, stops or switches track.
            if (willBurn || burnKey) restart({ subtitle, burn });
            else setChoice((c) => ({ ...c, subtitle, burn }));
          }}
        />
      )}
      {ended && next && (
        <div className="up-next">
          <span className="muted">Up next</span>
          <strong>
            {episodeLabel(season?.indexNumber, next.indexNumber, next.indexNumberEnd)} · {next.title}
          </strong>
          <button type="button" className="btn btn-primary" onClick={goNext} autoFocus>
            ▶ Play next episode
          </button>
        </div>
      )}
      {!info && !failure && (
        <div className="player-loading">
          <Loading />
        </div>
      )}
    </div>
  );
}

function MenuOption({ checked, onSelect, children }: { checked: boolean; onSelect: () => void; children: ReactNode }) {
  return (
    <li>
      <button
        type="button"
        role="menuitemradio"
        aria-checked={checked}
        className={checked ? "menu-option checked" : "menu-option"}
        onClick={onSelect}
      >
        <span className="menu-check" aria-hidden="true">
          {checked ? "●" : ""}
        </span>
        {children}
      </button>
    </li>
  );
}

function PlayerMenu(props: {
  section: MenuSection;
  info: PlaybackInfo;
  audios: MediaStream[];
  choice: Choice;
  onClose: () => void;
  onAudio: (index: number) => void;
  onQuality: (id: QualityId) => void;
  onSubtitle: (key: string | null, burn: boolean) => void;
}) {
  const { info, audios, choice, section } = props;
  const root = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const menu = root.current;
    (menu?.querySelector<HTMLButtonElement>("button.checked") ?? menu?.querySelector<HTMLButtonElement>("button"))?.focus();
  }, [section]);
  return (
    <div
      className="player-menu"
      id="player-menu"
      role="dialog"
      aria-label={section === "subtitles" ? "Subtitles" : "Audio and quality"}
      ref={root}
    >
      {section === "subtitles" ? (
        <section>
          <h3>Subtitles</h3>
          <ul role="menu" aria-label="Subtitles">
            <MenuOption checked={choice.subtitle === null} onSelect={() => props.onSubtitle(null, false)}>
              Off
            </MenuOption>
            {info.subtitles.map((s) => (
              <MenuOption
                key={s.key}
                checked={choice.subtitle === s.key && (s.format === "image" || !choice.burn)}
                onSelect={() => props.onSubtitle(s.key, false)}
              >
                {subtitleLabel(s)}
              </MenuOption>
            ))}
            {info.subtitles
              .filter((s) => s.styled)
              .map((s) => (
                <MenuOption
                  key={`${s.key}-burn`}
                  checked={choice.subtitle === s.key && choice.burn}
                  onSelect={() => props.onSubtitle(s.key, true)}
                >
                  {subtitleLabel(s)}, original styling
                </MenuOption>
              ))}
          </ul>
        </section>
      ) : (
        <div className="player-menu-cols">
          <section>
            <h3>Audio</h3>
            <ul role="menu" aria-label="Audio">
              {audios.map((a) => (
                <MenuOption key={a.index} checked={choice.audio === a.index} onSelect={() => props.onAudio(a.index)}>
                  {audioLabel(a)}
                </MenuOption>
              ))}
              {audios.length === 0 && <li className="muted small">No audio</li>}
            </ul>
          </section>
          <section>
            <h3>Quality</h3>
            <ul role="menu" aria-label="Quality">
              {QUALITIES.map((q) => (
                <MenuOption key={q.id} checked={choice.quality === q.id} onSelect={() => props.onQuality(q.id)}>
                  {q.label}
                </MenuOption>
              ))}
            </ul>
          </section>
        </div>
      )}
      <div className="player-menu-foot">
        <p className="muted small">{modeText(info)}</p>
        <button type="button" className="btn btn-ghost btn-sm" onClick={props.onClose}>
          Close
        </button>
      </div>
    </div>
  );
}
