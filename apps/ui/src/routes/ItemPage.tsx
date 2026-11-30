import type { ItemDetail, ItemSummary } from "@nitrate/api-client";
import { useState, type ReactNode } from "react";
import { Link, Redirect, useLocation, useSearch } from "wouter";
import { Artwork } from "../components/Artwork";
import { ProgressBar, progressFraction } from "../components/Cards";
import { ErrorState, Loading } from "../components/States";
import { TechDetails } from "../components/TechDetails";
import { api, call, errorMessage, useApi } from "../lib/api";
import { episodeLabel, formatClock, formatRuntime, pluralize } from "../lib/format";
import { useSession } from "../lib/session";

export default function ItemPage({ id }: { id: number }) {
  const item = useApi((signal) => call(api.GET("/api/v1/items/{id}", { params: { path: { id } }, signal })), [id]);

  if (item.error && !item.data) return <ErrorState message={item.error} onRetry={item.reload} />;
  if (!item.data) return <Loading />;
  const data = item.data;
  if (data.kind === "season") {
    const series = data.parents.find((p) => p.kind === "series");
    if (series) return <Redirect to={`/item/${series.id}?season=${data.id}`} replace />;
  }
  if (data.kind === "series" || data.kind === "season") return <SeriesView item={data} reload={item.reload} />;
  return <MediaView item={data} reload={item.reload} />;
}

function Hero({ item, children }: { item: ItemDetail; children: ReactNode }) {
  const hasBackdrop = item.images.some((i) => i.kind === "backdrop");
  return (
    <section className={hasBackdrop ? "hero has-backdrop" : "hero"}>
      {hasBackdrop && (
        <div className="hero-backdrop" aria-hidden="true">
          <Artwork item={item} kind="backdrop" width={1280} shape="wide" eager />
        </div>
      )}
      <div className="hero-content">
        <div className={item.kind === "episode" ? "hero-poster hero-poster-wide" : "hero-poster"}>
          <Artwork
            item={item}
            kind={item.kind === "episode" ? "thumb" : "poster"}
            width={480}
            shape={item.kind === "episode" ? "wide" : "poster"}
            eager
            sublabel={item.year ? String(item.year) : undefined}
          />
        </div>
        <div className="hero-info">{children}</div>
      </div>
    </section>
  );
}

function MetaLine({ item }: { item: ItemDetail }) {
  const parts: ReactNode[] = [];
  if (item.year) parts.push(item.year);
  if (item.runtimeMs) parts.push(formatRuntime(item.runtimeMs));
  if (item.officialRating) parts.push(<span className="rating-box">{item.officialRating}</span>);
  if (item.communityRating) parts.push(<span>★ {item.communityRating.toFixed(1)}</span>);
  if (item.kind === "series" && item.childCount) parts.push(pluralize(item.childCount, "season"));
  if (parts.length === 0) return null;
  return (
    <p className="meta-line">
      {parts.map((p, i) => (
        <span key={i} className="meta-part">
          {p}
        </span>
      ))}
    </p>
  );
}

function Overview({ item }: { item: ItemDetail }) {
  return (
    <>
      {item.genres.length > 0 && (
        <ul className="chips" aria-label="Genres">
          {item.genres.map((g) => (
            <li key={g} className="chip">
              {g}
            </li>
          ))}
        </ul>
      )}
      {item.tagline && <p className="tagline">{item.tagline}</p>}
      {item.overview ? <p className="overview">{item.overview}</p> : <p className="overview muted">No overview available.</p>}
    </>
  );
}

function useItemActions(item: { id: number; userData: { played: boolean } }, reload: () => void) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const run = async (fn: () => Promise<unknown>) => {
    setBusy(true);
    setError(null);
    try {
      await fn();
      reload();
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };
  const path = { params: { path: { id: item.id } } };
  return {
    busy,
    error,
    togglePlayed: () =>
      run(() =>
        item.userData.played
          ? call(api.DELETE("/api/v1/items/{id}/played", path))
          : call(api.POST("/api/v1/items/{id}/played", path)),
      ),
    refresh: () => run(() => call(api.POST("/api/v1/items/{id}/refresh", path))),
  };
}

function WatchedButton({ played, busy, onClick }: { played: boolean; busy: boolean; onClick: () => void }) {
  return (
    <button type="button" className={played ? "btn btn-ghost is-on" : "btn btn-ghost"} onClick={onClick} disabled={busy} aria-pressed={played}>
      {played ? "✓ Watched" : "Mark watched"}
    </button>
  );
}

function AdminRefresh({ onClick, busy }: { onClick: () => void; busy: boolean }) {
  const { user } = useSession();
  if (user.role !== "admin") return null;
  return (
    <button type="button" className="btn btn-ghost" onClick={onClick} disabled={busy}>
      Refresh metadata
    </button>
  );
}

function MediaView({ item, reload }: { item: ItemDetail; reload: () => void }) {
  const actions = useItemActions(item, reload);
  const season = item.parents.find((p) => p.kind === "season");
  const series = item.parents.find((p) => p.kind === "series");
  const resumeMs = !item.userData.played ? item.userData.positionMs : 0;
  const playable = item.files.length > 0;

  return (
    <div className="page page-item">
      <Hero item={item}>
        {item.kind === "episode" && (
          <nav className="breadcrumbs" aria-label="Breadcrumbs">
            {series && <Link href={`/item/${series.id}`}>{series.title}</Link>}
            {series && season && <span aria-hidden="true">›</span>}
            {season && series && (
              <Link href={`/item/${series.id}?season=${season.id}`}>
                {season.title || `Season ${season.indexNumber ?? ""}`}
              </Link>
            )}
          </nav>
        )}
        <h1 className="item-title">{item.title}</h1>
        {item.kind === "episode" && (
          <p className="item-subtitle">{episodeLabel(season?.indexNumber, item.indexNumber, item.indexNumberEnd)}</p>
        )}
        {item.originalTitle && item.originalTitle !== item.title && <p className="muted">{item.originalTitle}</p>}
        <MetaLine item={item} />
        <div className="actions">
          {!playable ? (
            <span className="muted">No playable file.</span>
          ) : resumeMs > 0 ? (
            <>
              <Link href={`/play/${item.id}`} className="btn btn-primary btn-lg">
                ▶ Resume from {formatClock(resumeMs)}
              </Link>
              <Link href={`/play/${item.id}?t=0`} className="btn btn-ghost btn-lg">
                From beginning
              </Link>
            </>
          ) : (
            <Link href={`/play/${item.id}?t=0`} className="btn btn-primary btn-lg">
              ▶ Play
            </Link>
          )}
          <WatchedButton played={item.userData.played} busy={actions.busy} onClick={actions.togglePlayed} />
          <AdminRefresh onClick={actions.refresh} busy={actions.busy} />
        </div>
        {resumeMs > 0 && item.runtimeMs ? (
          <div className="hero-progress">
            <ProgressBar value={progressFraction(item)} />
            <span className="muted">{formatRuntime(item.runtimeMs - resumeMs)} left</span>
          </div>
        ) : null}
        {actions.error && <p className="form-error">{actions.error}</p>}
        <Overview item={item} />
      </Hero>
      <TechDetails files={item.files} />
    </div>
  );
}

function SeriesView({ item, reload }: { item: ItemDetail; reload: () => void }) {
  const actions = useItemActions(item, reload);
  const search = useSearch();
  const [, navigate] = useLocation();
  const seasons = useApi(
    (signal) => call(api.GET("/api/v1/items/{id}/children", { params: { path: { id: item.id } }, signal })),
    [item.id, item.userData.played],
  );
  const wanted = Number(new URLSearchParams(search).get("season"));
  const list = seasons.data ?? [];
  const selected = list.find((s) => s.id === wanted) ?? list.find((s) => s.unplayedCount > 0) ?? list[0];

  return (
    <div className="page page-item">
      <Hero item={item}>
        <h1 className="item-title">{item.title}</h1>
        <MetaLine item={item} />
        <div className="actions">
          <WatchedButton played={item.userData.played} busy={actions.busy} onClick={actions.togglePlayed} />
          <AdminRefresh onClick={actions.refresh} busy={actions.busy} />
        </div>
        {actions.error && <p className="form-error">{actions.error}</p>}
        <Overview item={item} />
      </Hero>

      <section className="seasons" aria-label="Seasons">
        {seasons.error && <ErrorState message={seasons.error} onRetry={seasons.reload} />}
        {!seasons.data && !seasons.error && <Loading />}
        {seasons.data && list.length === 0 && <p className="muted">No seasons found.</p>}
        {list.length > 0 && (
          <div className="season-tabs" role="group" aria-label="Choose a season">
            {list.map((s) => (
              <button
                key={s.id}
                type="button"
                className={s === selected ? "tab active" : "tab"}
                aria-pressed={s === selected}
                onClick={() => navigate(`/item/${item.id}?season=${s.id}`, { replace: true })}
              >
                {s.title || `Season ${s.indexNumber ?? "?"}`}
                {s.unplayedCount > 0 && <span className="tab-count">{s.unplayedCount}</span>}
              </button>
            ))}
          </div>
        )}
        {selected && <EpisodeList key={selected.id} season={selected} onChange={seasons.reload} />}
      </section>
    </div>
  );
}

function EpisodeList({ season, onChange }: { season: ItemSummary; onChange: () => void }) {
  const episodes = useApi(
    (signal) => call(api.GET("/api/v1/items/{id}/children", { params: { path: { id: season.id } }, signal })),
    [season.id, season.unplayedCount],
  );
  // The children list has no overviews; fetch each episode's detail for them (one season at a time).
  const details = useApi(
    async (signal) => {
      const eps = episodes.data ?? [];
      const all = await Promise.all(
        eps.map((e) =>
          call(api.GET("/api/v1/items/{id}", { params: { path: { id: e.id } }, signal })).catch(() => null),
        ),
      );
      const map = new Map<number, string>();
      for (const d of all) if (d?.overview) map.set(d.id, d.overview);
      return map;
    },
    [episodes.data],
  );

  if (episodes.error) return <ErrorState message={episodes.error} onRetry={episodes.reload} />;
  if (!episodes.data) return <Loading />;
  const list = episodes.data;
  if (list.length === 0) return <p className="muted">No episodes in this season.</p>;
  const next =
    list.find((e) => e.userData.positionMs > 0 && !e.userData.played) ?? list.find((e) => !e.userData.played);

  return (
    <>
      {next && (
        <div className="actions season-actions">
          <Link
            href={next.userData.positionMs > 0 ? `/play/${next.id}` : `/play/${next.id}?t=0`}
            className="btn btn-primary"
          >
            ▶ {next.userData.positionMs > 0 ? "Resume" : "Play"} {episodeLabel(season.indexNumber, next.indexNumber, next.indexNumberEnd)}
          </Link>
        </div>
      )}
      <ol className="episodes">
        {list.map((ep) => (
          <EpisodeRow
            key={ep.id}
            ep={ep}
            seasonNumber={season.indexNumber}
            overview={details.data?.get(ep.id)}
            onChange={() => {
              episodes.reload();
              onChange();
            }}
          />
        ))}
      </ol>
    </>
  );
}

function EpisodeRow({
  ep,
  seasonNumber,
  overview,
  onChange,
}: {
  ep: ItemSummary;
  seasonNumber: number | null | undefined;
  overview: string | undefined;
  onChange: () => void;
}) {
  const actions = useItemActions(ep, onChange);
  const resume = ep.userData.positionMs > 0 && !ep.userData.played;
  const label = episodeLabel(seasonNumber, ep.indexNumber, ep.indexNumberEnd);
  return (
    <li className="episode">
      <Link href={`/play/${ep.id}${resume ? "" : "?t=0"}`} className="episode-thumb card-link" aria-label={`${resume ? "Resume" : "Play"} ${label} ${ep.title}`}>
        <div className="card-media">
          <Artwork item={ep} kind="thumb" width={480} shape="wide" label={`Episode ${ep.indexNumber ?? ""}`} sublabel={ep.title === `Episode ${ep.indexNumber ?? ""}` ? undefined : ep.title} />
          <span className="play-overlay" aria-hidden="true">
            ▶
          </span>
          <ProgressBar value={progressFraction(ep)} />
        </div>
      </Link>
      <div className="episode-info">
        <h3 className="episode-title">
          <Link href={`/item/${ep.id}`}>
            {ep.indexNumber !== null && ep.indexNumber !== undefined ? `${ep.indexNumber}. ` : ""}
            {ep.title}
          </Link>
        </h3>
        <p className="meta-line">
          <span className="meta-part">{label}</span>
          {ep.runtimeMs ? <span className="meta-part">{formatRuntime(ep.runtimeMs)}</span> : null}
          {ep.premiereDate ? <span className="meta-part">{ep.premiereDate}</span> : null}
          {resume && <span className="meta-part">{formatClock(ep.userData.positionMs)} watched</span>}
        </p>
        {overview && <p className="episode-overview">{overview}</p>}
      </div>
      <div className="episode-actions">
        <button
          type="button"
          className={ep.userData.played ? "btn-icon is-on" : "btn-icon"}
          onClick={actions.togglePlayed}
          disabled={actions.busy}
          aria-pressed={ep.userData.played}
          aria-label={ep.userData.played ? `Mark ${ep.title} unwatched` : `Mark ${ep.title} watched`}
          title={ep.userData.played ? "Watched" : "Mark watched"}
        >
          ✓
        </button>
      </div>
    </li>
  );
}
