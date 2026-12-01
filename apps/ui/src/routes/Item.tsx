import type { ItemDetail, ItemSummary } from "@nitrate/api-client";
import { Check, Ellipsis, Play, RotateCcw } from "lucide-react";
import { useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Link, Navigate, useSearchParams } from "react-router";
import { isApiError } from "@/api/client";
import { useChildren, useEpisodeOverviews, useItem, useRefreshItem, useSetPlayed } from "@/api/queries";
import { Artwork } from "@/components/Artwork";
import { Button, IconButton } from "@/components/Button";
import { Icon } from "@/components/Icon";
import { ProgressBar, progressOf } from "@/components/MediaCard";
import { Menu, MenuItem } from "@/components/Menu";
import { Page } from "@/components/Page";
import { Delayed, Skeleton, SkeletonText } from "@/components/Skeleton";
import { ErrorState, NotFound } from "@/components/States";
import { Tabs } from "@/components/Tabs";
import { TechDetails } from "@/components/TechDetails";
import { toast } from "@/components/Toast";
import { errorText } from "@/lib/errors";
import { episodeLabel, formatCalendarDate, formatClock, formatRemaining, formatRuntime, joinMeta } from "@/lib/format";
import type { Crumb } from "@/lib/pageTitle";
import { useIsAdmin } from "@/lib/session";
import s from "./Item.module.css";

/** Details page (DESIGN.md §7.4): movie, series or episode. Seasons redirect to their series. */
export default function Item({ id }: { id: number }) {
  const { t } = useTranslation();
  const item = useItem(id);
  if (item.error && !item.data)
    return isApiError(item.error, 404) ? <NotFound /> : <ErrorState error={item.error} onRetry={() => void item.refetch()} page />;
  if (!item.data)
    return (
      <Page title={t("item.loading")} hideTitle wide>
        <Delayed>
          <HeroSkeleton />
        </Delayed>
      </Page>
    );
  const data = item.data;
  if (data.kind === "season") {
    const series = data.parents.find((p) => p.kind === "series");
    if (series) return <Navigate to={`/item/${series.id}?season=${data.id}`} replace />;
  }
  return data.kind === "series" || data.kind === "season" ? <SeriesView item={data} /> : <MediaView item={data} />;
}

function crumbsOf(item: ItemDetail): Crumb[] {
  const series = item.parents.find((p) => p.kind === "series");
  const season = item.parents.find((p) => p.kind === "season");
  const out: Crumb[] = [];
  if (series) out.push({ label: series.title, to: `/item/${series.id}` });
  if (series && season) out.push({ label: season.title || episodeLabel(season.indexNumber, null), to: `/item/${series.id}?season=${season.id}` });
  return out;
}

/** Backdrop (with scrim) → poster → title → metadata → actions → synopsis. */
function Hero({ item, children }: { item: ItemDetail; children: ReactNode }) {
  const hasBackdrop = item.images.some((i) => i.kind === "backdrop");
  return (
    <section className={s.hero}>
      {hasBackdrop && (
        <div className={s.backdrop} aria-hidden="true">
          <Artwork item={item} kind="backdrop" shape="landscape" width={1280} eager className={s.backdropArt} />
        </div>
      )}
      <div className={s.heroContent}>
        <div className={item.kind === "episode" ? s.thumb : s.poster}>
          <Artwork
            item={item}
            kind={item.kind === "episode" ? "thumb" : "poster"}
            shape={item.kind === "episode" ? "landscape" : "poster"}
            width={item.kind === "episode" ? 360 : 240}
            eager
          />
        </div>
        <div className={s.info}>{children}</div>
      </div>
    </section>
  );
}

function MetaLine({ item }: { item: ItemDetail }) {
  const { t } = useTranslation();
  const line = joinMeta([
    item.year,
    formatRuntime(item.runtimeMs),
    item.officialRating,
    item.communityRating ? `★ ${item.communityRating.toFixed(1)}` : "",
    item.kind === "series" && item.childCount ? t("item.seasons", { count: item.childCount }) : "",
    item.genres.slice(0, 3).join(", "),
  ]);
  return line ? <p className={s.meta}>{line}</p> : null;
}

/** Synopsis clamped to 3 lines with "More" to expand in place (§7.2). Absent synopsis: nothing. */
function Synopsis({ text }: { text: string | null | undefined }) {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  if (!text) return null;
  const long = text.length > 280;
  return (
    <div className={s.synopsis}>
      <p className={open || !long ? s.overview : s.overviewClamped}>{text}</p>
      {long && (
        <button type="button" className={s.more} onClick={() => setOpen((v) => !v)} aria-expanded={open}>
          {open ? t("common.less") : t("common.more")}
        </button>
      )}
    </div>
  );
}

/** Watched toggle: optimistic, with Undo in the toast (§6.7). */
function useWatchedToggle(item: { id: number; title: string; userData: { played: boolean } }) {
  const { t } = useTranslation();
  const setPlayed = useSetPlayed();
  return () => {
    const played = !item.userData.played;
    setPlayed.mutate(
      { id: item.id, played },
      {
        onSuccess: () =>
          toast({
            title: played ? t("item.markedWatched", { title: item.title }) : t("item.markedUnwatched", { title: item.title }),
            action: { label: t("common.undo"), onClick: () => setPlayed.mutate({ id: item.id, played: !played }) },
          }),
        onError: (e) => toast({ title: errorText(e), tone: "error" }),
      },
    );
  };
}

function MoreMenu({ item }: { item: ItemDetail }) {
  const { t } = useTranslation();
  const admin = useIsAdmin();
  const refresh = useRefreshItem();
  if (!admin) return null;
  return (
    <Menu trigger={<IconButton icon={Ellipsis} label={t("common.moreActions")} variant="secondary" />}>
      <MenuItem
        onSelect={() =>
          refresh.mutate(item.id, {
            onSuccess: () => toast({ title: t("item.refreshQueued") }),
            onError: (e) => toast({ title: errorText(e), tone: "error" }),
          })
        }
      >
        {t("item.refreshMetadata")}
      </MenuItem>
    </Menu>
  );
}

function MediaView({ item }: { item: ItemDetail }) {
  const { t } = useTranslation();
  const toggleWatched = useWatchedToggle(item);
  const season = item.parents.find((p) => p.kind === "season");
  const resumeMs = item.userData.played ? 0 : item.userData.positionMs;
  const playable = item.files.length > 0;
  return (
    <Page title={item.title} hideTitle wide crumbs={crumbsOf(item)}>
      <Hero item={item}>
        {item.kind === "episode" && <p className={s.kicker}>{episodeLabel(season?.indexNumber, item.indexNumber, item.indexNumberEnd)}</p>}
        <h1 className={s.title}>{item.title}</h1>
        {item.originalTitle && item.originalTitle !== item.title && <p className={s.original}>{item.originalTitle}</p>}
        <MetaLine item={item} />
        <div className={s.actions}>
          {playable &&
            (resumeMs > 0 ? (
              <>
                <Button asChild variant="primary" size="lg">
                  <Link to={`/play/${item.id}`}>
                    <Icon icon={Play} size="lg" />
                    {t("item.resumeFrom", { time: formatClock(resumeMs) })}
                  </Link>
                </Button>
                <Button asChild variant="secondary" size="lg">
                  <Link to={`/play/${item.id}?t=0`}>
                    <Icon icon={RotateCcw} size="md" />
                    {t("item.fromBeginning")}
                  </Link>
                </Button>
              </>
            ) : (
              <Button asChild variant="primary" size="lg">
                <Link to={`/play/${item.id}?t=0`}>
                  <Icon icon={Play} size="lg" />
                  {t("item.play")}
                </Link>
              </Button>
            ))}
          <IconButton
            icon={Check}
            label={item.userData.played ? t("item.markUnwatched") : t("item.markWatched")}
            pressed={item.userData.played}
            variant="secondary"
            size="lg"
            onClick={toggleWatched}
          />
          <MoreMenu item={item} />
        </div>
        {!playable && <p className={s.note}>{t("item.noFile")}</p>}
        {resumeMs > 0 && item.runtimeMs ? (
          <div className={s.progress}>
            <span className={s.progressTrack}>
              <ProgressBar value={progressOf(item)} />
            </span>
            <span className={s.note}>{formatRemaining(item.runtimeMs - resumeMs)}</span>
          </div>
        ) : null}
        <Synopsis text={item.overview} />
      </Hero>
      <div className={s.below}>
        <TechDetails files={item.files} />
      </div>
    </Page>
  );
}

function SeriesView({ item }: { item: ItemDetail }) {
  const { t } = useTranslation();
  const toggleWatched = useWatchedToggle(item);
  const [params, setParams] = useSearchParams();
  const seasons = useChildren(item.id);
  const list = seasons.data ?? [];
  const wanted = Number(params.get("season"));
  const selected = list.find((x) => x.id === wanted) ?? list.find((x) => x.unplayedCount > 0) ?? list[0];

  return (
    <Page title={item.title} hideTitle wide>
      <Hero item={item}>
        <h1 className={s.title}>{item.title}</h1>
        {item.originalTitle && item.originalTitle !== item.title && <p className={s.original}>{item.originalTitle}</p>}
        <MetaLine item={item} />
        <div className={s.actions}>
          <IconButton
            icon={Check}
            label={item.userData.played ? t("item.markUnwatched") : t("item.markWatched")}
            pressed={item.userData.played}
            variant="secondary"
            size="lg"
            onClick={toggleWatched}
          />
          <MoreMenu item={item} />
        </div>
        <Synopsis text={item.overview} />
      </Hero>
      <section className={s.below} aria-label={t("item.seasonsLabel")}>
        {seasons.error && !seasons.data ? (
          <ErrorState error={seasons.error} onRetry={() => void seasons.refetch()} />
        ) : !seasons.data ? (
          <Delayed>
            <SkeletonText lines={4} />
          </Delayed>
        ) : list.length === 0 ? (
          <p className={s.note}>{t("item.noSeasons")}</p>
        ) : (
          <>
            <Tabs
              label={t("item.chooseSeason")}
              value={String(selected?.id ?? "")}
              onValueChange={(v) => setParams({ season: v }, { replace: true, preventScrollReset: true })}
              tabs={list.map((x) => ({
                value: String(x.id),
                label: (
                  <>
                    {x.title || episodeLabel(x.indexNumber, null)}
                    {x.unplayedCount > 0 && <span className={s.tabCount}>{x.unplayedCount}</span>}
                  </>
                ),
              }))}
            />
            {selected && <Episodes key={selected.id} season={selected} />}
          </>
        )}
      </section>
      <div className={s.below}>
        <TechDetails files={item.files} />
      </div>
    </Page>
  );
}

function Episodes({ season }: { season: ItemSummary }) {
  const { t } = useTranslation();
  const episodes = useChildren(season.id);
  const overviews = useEpisodeOverviews(episodes.data);
  if (episodes.error && !episodes.data) return <ErrorState error={episodes.error} onRetry={() => void episodes.refetch()} />;
  if (!episodes.data)
    return (
      <Delayed>
        <SkeletonText lines={6} />
      </Delayed>
    );
  const list = episodes.data;
  if (list.length === 0) return <p className={s.note}>{t("item.noEpisodes")}</p>;
  const next = list.find((e) => e.userData.positionMs > 0 && !e.userData.played) ?? list.find((e) => !e.userData.played);
  return (
    <div className={s.episodes}>
      {next && (
        <div>
          <Button asChild variant="primary" size="lg">
            <Link to={next.userData.positionMs > 0 ? `/play/${next.id}` : `/play/${next.id}?t=0`}>
              <Icon icon={Play} size="lg" />
              {next.userData.positionMs > 0
                ? t("item.resumeEpisode", { episode: episodeLabel(season.indexNumber, next.indexNumber, next.indexNumberEnd) })
                : t("item.playEpisode", { episode: episodeLabel(season.indexNumber, next.indexNumber, next.indexNumberEnd) })}
            </Link>
          </Button>
        </div>
      )}
      <ol className={s.episodeList}>
        {list.map((ep) => (
          <Episode key={ep.id} ep={ep} seasonNumber={season.indexNumber} overview={overviews.data?.get(ep.id)} />
        ))}
      </ol>
    </div>
  );
}

function Episode({ ep, seasonNumber, overview }: { ep: ItemSummary; seasonNumber: number | null | undefined; overview: string | undefined }) {
  const { t } = useTranslation();
  const toggleWatched = useWatchedToggle(ep);
  const resume = ep.userData.positionMs > 0 && !ep.userData.played;
  const label = episodeLabel(seasonNumber, ep.indexNumber, ep.indexNumberEnd);
  return (
    <li className={s.episode}>
      <Link
        to={`/play/${ep.id}${resume ? "" : "?t=0"}`}
        className={s.episodeThumb}
        aria-label={resume ? t("item.resumeTitle", { title: `${label} · ${ep.title}` }) : t("item.playTitle", { title: `${label} · ${ep.title}` })}
      >
        <Artwork item={ep} kind="thumb" shape="landscape" width={280} />
        <span className={s.thumbProgress}>
          <ProgressBar value={progressOf(ep)} />
        </span>
      </Link>
      <div className={s.episodeInfo}>
        <h3 className={s.episodeTitle}>
          <Link to={`/item/${ep.id}`}>{ep.title}</Link>
        </h3>
        <p className={s.meta}>
          {joinMeta([label, formatRuntime(ep.runtimeMs), formatCalendarDate(ep.premiereDate), resume && ep.runtimeMs ? formatRemaining(ep.runtimeMs - ep.userData.positionMs) : ""])}
        </p>
        {overview && <p className={s.episodeOverview}>{overview}</p>}
      </div>
      <IconButton
        icon={Check}
        label={ep.userData.played ? t("item.markUnwatchedTitle", { title: ep.title }) : t("item.markWatchedTitle", { title: ep.title })}
        pressed={ep.userData.played}
        onClick={toggleWatched}
      />
    </li>
  );
}

function HeroSkeleton() {
  return (
    <div className={s.heroContent} aria-hidden="true">
      <div className={s.poster}>
        <Skeleton className={s.skeletonPoster} />
      </div>
      <div className={s.info}>
        <Skeleton className={s.skeletonTitle} />
        <SkeletonText lines={4} />
      </div>
    </div>
  );
}