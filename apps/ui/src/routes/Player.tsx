import { itemStreamUrl, type ItemDetail, type ItemSummary } from "@nitrate/api-client";
import { useEffect, useRef, useState } from "react";
import { useLocation, useSearch } from "wouter";
import { ErrorState, Loading } from "../components/States";
import { api, call, useApi } from "../lib/api";
import { codecName, containerName, episodeLabel } from "../lib/format";
import "../styles/player.css";

/** Progress is reported this often while playing (plus on pause, seek, end and page hide). */
const REPORT_EVERY_MS = 10_000;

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

function PlayerView({ item, onBack }: { item: ItemDetail; onBack: () => void }) {
  const videoRef = useRef<HTMLVideoElement>(null);
  const lastSent = useRef(-1);
  const [failure, setFailure] = useState<"unsupported" | "network" | null>(null);
  const [ended, setEnded] = useState(false);
  const [idle, setIdle] = useState(false);
  const search = useSearch();
  const [, navigate] = useLocation();
  const next = useNextEpisode(item);

  const file = item.files[0];
  const t = new URLSearchParams(search).get("t");
  const startMs = t !== null && !Number.isNaN(Number(t)) ? Number(t) * 1000 : item.userData.played ? 0 : item.userData.positionMs;
  const durationMs = file?.durationMs ?? item.runtimeMs ?? null;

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
    const onVisibility = () => {
      if (document.visibilityState === "hidden") onHide();
    };
    window.addEventListener("pagehide", onHide);
    document.addEventListener("visibilitychange", onVisibility);
    return () => {
      window.clearInterval(timer);
      window.removeEventListener("pagehide", onHide);
      document.removeEventListener("visibilitychange", onVisibility);
      reportRef.current(true);
    };
  }, []);

  // Esc goes back (in fullscreen the browser uses Esc to leave fullscreen first).
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !document.fullscreenElement) onBack();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onBack]);

  // Hide the overlay after a few seconds without pointer movement while playing.
  useEffect(() => {
    if (idle) return;
    const timer = window.setTimeout(() => {
      if (videoRef.current && !videoRef.current.paused) setIdle(true);
    }, 3000);
    return () => window.clearTimeout(timer);
  }, [idle]);

  const video = file?.streams.find((s) => s.kind === "video");
  const audio = file?.streams.find((s) => s.kind === "audio" && s.isDefault) ?? file?.streams.find((s) => s.kind === "audio");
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
      {next && (
        <button type="button" className={ended ? "btn btn-primary" : "btn btn-ghost"} onClick={goNext}>
          Next episode ›
          <span className="sr-only"> {next.title}</span>
        </button>
      )}
    </div>
  );

  if (!file)
    return (
      <div className="player player-message">
        {overlay}
        <ErrorState title="Nothing to play" message="This item has no media file." />
      </div>
    );

  if (failure) {
    const codecs = [
      file.container ? `Container: ${containerName(file.container)}` : null,
      video ? `Video: ${codecName(video.codec)}${video.profile ? ` (${video.profile})` : ""}` : null,
      audio ? `Audio: ${codecName(audio.codec)}` : null,
    ].filter(Boolean);
    return (
      <div className="player player-message">
        {overlay}
        <div className="state" role="alert">
          {failure === "unsupported" ? (
            <>
              <h2>This browser can't play this file directly</h2>
              <p className="muted">
                {codecs.join(" · ")}
              </p>
              <p className="muted">
                Server-side transcoding, which converts files on the fly for any device, arrives in the next phase of
                Nitrate. Until then, try a browser or device that supports these formats.
              </p>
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
            {failure === "network" && (
              <button type="button" className="btn btn-ghost" onClick={() => setFailure(null)}>
                Try again
              </button>
            )}
          </div>
        </div>
      </div>
    );
  }

  return (
    <div
      className={idle ? "player idle" : "player"}
      onMouseMove={() => setIdle(false)}
      onTouchStart={() => setIdle(false)}
      onKeyDown={() => setIdle(false)}
    >
      <video
        ref={(el) => {
          // Keep the last element after unmount so the final progress report can read it.
          if (el) videoRef.current = el;
        }}
        className="player-video"
        src={itemStreamUrl(item.id, file.id)}
        controls
        autoPlay
        playsInline
        preload="auto"
        onLoadedMetadata={(e) => {
          const v = e.currentTarget;
          // Chromium may "play" a file whose video codec it lacks as audio only.
          if (video && v.videoWidth === 0) {
            setFailure("unsupported");
            return;
          }
          if (startMs > 0) v.currentTime = startMs / 1000;
          lastSent.current = startMs;
        }}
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
          const code = e.currentTarget.error?.code;
          setFailure(code === MediaError.MEDIA_ERR_NETWORK ? "network" : "unsupported");
        }}
      />
      {overlay}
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
    </div>
  );
}
