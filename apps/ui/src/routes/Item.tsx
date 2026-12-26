import { itemImageUrl, type ChildItem, type ItemDetail, type ItemSummary, type MediaFile } from "@truckbed/api-client";
import { Check, ChevronDown, Ellipsis, Play } from "lucide-react";
import { lazy, useEffect, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Link, Navigate, useNavigate, useSearchParams } from "react-router";
import { isApiError } from "@/api/client";
import { useChildren, useItem, usePreferences, useRefreshItem, useSimilar, useUpdatePreferences } from "@/api/queries";
import { useNextEpisode } from "@/api/seriesPlayback";
import { Artwork } from "@/components/Artwork";
import { Button, IconButton } from "@/components/Button";
import { Icon } from "@/components/Icon";
import { MediaCard, ProgressBar, progressOf } from "@/components/MediaCard";
import { Menu, MenuItem, MenuLabel, MenuNote, MenuSeparator } from "@/components/Menu";
import { Page } from "@/components/Page";
import { PlayLink, usePlayOff } from "@/components/PlayLink";
import { Requested } from "@/components/Requested";
import { Row, RowItem, rowWidth } from "@/components/Row";
import { Delayed, Skeleton, SkeletonText } from "@/components/Skeleton";
import { ErrorState, NotFound } from "@/components/States";
import { TabPanel, Tabs } from "@/components/Tabs";
import { TechDetails } from "@/components/TechDetails";
import { toast } from "@/components/Toast";
import { errorText } from "@/lib/errors";
import { episodeLabel, formatCalendarDate, formatClock, formatRemaining, formatRuntime, joinMeta } from "@/lib/format";
import { usePageBack, type Crumb } from "@/lib/pageTitle";
import { useCan, useFileDetails, usePlaylistsOn } from "@/lib/session";
import { settle } from "@/lib/settle";
import { isTyping, useShortcutsEnabled } from "@/lib/shortcuts";
import { useMediaQuery } from "@/lib/useMediaQuery";
import { isWatched, useWatchedToggle } from "@/lib/useWatchedToggle";
import { bestVersion, versionLabels } from "@/lib/versions";
import s from "./Item.module.css";

const AddToPlaylist = lazy(() => import("@/components/AddToPlaylist"));
const FixMatch = lazy(() => import("@/components/FixMatch"));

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

/** Phones: a title with nothing above it (a movie, a series) gets the top bar's Back. */
function usePhoneBack(wanted: boolean) {
  const phone = !useMediaQuery("(min-width: 900px)");
  usePageBack(wanted && phone ? "history" : null);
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

/** The title, or the clear-art logo in its place when there is one (DESIGN.md §7.1). */
function Title({ item }: { item: ItemDetail }) {
  const logo = itemImageUrl(item, "logo", Math.round(480 * (window.devicePixelRatio || 1)));
  const [failed, setFailed] = useState(false);
  if (!logo || failed) return <h1 className={s.title}>{item.title}</h1>;
  return (
    <h1 className={s.logoTitle}>
      <img className={s.logo} src={logo} alt={item.title} onError={() => setFailed(true)} />
    </h1>
  );
}

/** `W` toggles watched on a details page (DESIGN.md §7.3), unless typing in a field. */
function useWatchedKey(toggle: () => void) {
  const enabled = useShortcutsEnabled();
  useEffect(() => {
    if (!enabled) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "w" && e.key !== "W") return;
      if (e.altKey || e.ctrlKey || e.metaKey || e.defaultPrevented || isTyping(e.target)) return;
      e.preventDefault();
      toggle();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  });
}

/**
 * Technical details, collapsed by default; open/closed is remembered (§7.4, §11). Absent for
 * a role without file details: the server sends none.
 */
function RememberedTechDetails({ item }: { item: ItemDetail }) {
  const { t } = useTranslation();
  const prefs = usePreferences().data;
  const update = useUpdatePreferences();
  const refreshes = useCan("manage_libraries");
  const fixes = useFixesMatch(item) && item.matchSource !== undefined;
  const fileDetails = useFileDetails();
  if (!fileDetails) return null;
  return (
    <TechDetails
      files={item.files}
      open={prefs?.disclosure.techDetails ?? false}
      onOpenChange={(open) => update.update((p) => ({ ...p, disclosure: { ...p.disclosure, techDetails: open } }))}
      actions={
        refreshes ? (
          <>
            {fixes && <p className={s.matchSource}>{t(`item.matchSource.${item.matchSource ?? "none"}`)}</p>}
            <RefreshAction item={item} />
            {fixes && <FixMatchAction item={item} />}
          </>
        ) : null
      }
    />
  );
}

/** Whether the user can say which entry at the metadata provider the title is. Seasons and episodes follow their series. */
function useFixesMatch(item: ItemDetail): boolean {
  return useCan("manage_libraries") && (item.kind === "movie" || item.kind === "series");
}

/** The Fix match dialog, mounted while it is open. */
function MatchDialog({ item, onClose }: { item: ItemDetail; onClose: () => void }) {
  return (
    <Requested onGone={onClose}>
      <FixMatch item={item} onClose={onClose} />
    </Requested>
  );
}

function FixMatchAction({ item }: { item: ItemDetail }) {
  const { t } = useTranslation();
  const [fixing, setFixing] = useState(false);
  return (
    <>
      <Button size="sm" variant="secondary" onClick={() => setFixing(true)}>
        {t("item.fixMatch")}
      </Button>
      {fixing && <MatchDialog item={item} onClose={() => setFixing(false)} />}
    </>
  );
}

function RefreshAction({ item }: { item: ItemDetail }) {
  const { t } = useTranslation();
  const refresh = useRefreshItem();
  return (
    <Button
      size="sm"
      variant="secondary"
      loading={refresh.isPending}
      onClick={() =>
        settle(
          refresh.mutateAsync(item.id),
          () => toast({ title: t("item.refreshQueued") }),
          (e) => toast({ title: errorText(e), tone: "error" }),
        )
      }
    >
      {t("item.refreshMetadata")}
    </Button>
  );
}

/** "More like this" (§7.4): hidden when there's nothing to show. */
function SimilarRow({ item }: { item: ItemDetail }) {
  const { t } = useTranslation();
  const similar = useSimilar(item.id);
  if (!similar.data?.length) return null;
  return (
    <Row title={t("item.moreLikeThis")} shape="poster">
      {similar.data.map((x) => (
        <RowItem key={x.id}>
          <MediaCard item={x} width={rowWidth("poster")} />
        </RowItem>
      ))}
    </Row>
  );
}

/**
 * Play / Resume (primary) with a "▾" for the rest: play from the start, and the version
 * picker for items with several files (DESIGN.md §7.2).
 */
function PlayButtons({ item }: { item: ItemDetail }) {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const playOff = usePlayOff();
  const best = bestVersion(item.files);
  const [chosen, setChosen] = useState<number | null>(null);
  const file: MediaFile | undefined = item.files.find((f) => f.id === chosen) ?? best;
  if (!file) return null;
  const resumeMs = item.userData.played ? 0 : item.userData.positionMs;
  const fileParam = item.files.length > 1 ? `file=${file.id}` : "";
  const url = (fromStart: boolean) => {
    const q = [fileParam, fromStart ? "t=0" : ""].filter(Boolean).join("&");
    return `/play/${item.id}${q ? `?${q}` : ""}`;
  };
  const more = resumeMs > 0 || item.files.length > 1;
  const labels = versionLabels(item.files);
  return (
    <div className={s.split}>
      <Button asChild variant="primary" size="lg" className={more ? s.splitMain : undefined}>
        <PlayLink to={url(resumeMs === 0)} data-nav-entry="">
          <Icon icon={Play} size="lg" />
          {resumeMs > 0 ? t("item.resumeFrom", { time: formatClock(resumeMs) }) : t("item.play")}
        </PlayLink>
      </Button>
      {more && (
        <Menu
          label={t("item.playOptions")}
          trigger={<IconButton icon={ChevronDown} label={t("item.playOptions")} variant="primary" size="lg" className={s.splitMore} />}
        >
          {resumeMs > 0 && playOff && <MenuNote>{playOff}</MenuNote>}
          {resumeMs > 0 && <MenuItem disabled={Boolean(playOff)} onSelect={() => void navigate(url(true))}>{t("item.fromBeginning")}</MenuItem>}
          {item.files.length > 1 && (
            <>
              {resumeMs > 0 && <MenuSeparator />}
              <MenuLabel>{t("item.version")}</MenuLabel>
              {item.files.map((f) => (
                <MenuItem key={f.id} onSelect={() => setChosen(f.id)}>
                  <span className={s.versionItem}>
                    <span className={s.versionCheck}>{f.id === file.id && <Icon icon={Check} size="sm" />}</span>
                    {labels[f.id]}
                    {f.id === best?.id && <span className={s.versionHint}>{t("item.bestVersion")}</span>}
                  </span>
                </MenuItem>
              ))}
            </>
          )}
        </Menu>
      )}
    </div>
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

function MoreMenu({ item }: { item: ItemDetail }) {
  const { t } = useTranslation();
  const refreshes = useCan("manage_libraries");
  const fixes = useFixesMatch(item);
  const playlists = usePlaylistsOn();
  const refresh = useRefreshItem();
  const [adding, setAdding] = useState(false);
  const [fixing, setFixing] = useState(false);
  if (!refreshes && !playlists) return null;
  return (
    <>
      <Menu trigger={<IconButton icon={Ellipsis} label={t("common.moreActions")} variant="secondary" size="lg" />}>
        {playlists && <MenuItem onSelect={() => setAdding(true)}>{t("playlists.add")}</MenuItem>}
        {refreshes && (
          <MenuItem
            onSelect={() =>
              settle(
                refresh.mutateAsync(item.id),
                () => toast({ title: t("item.refreshQueued") }),
                (e) => toast({ title: errorText(e), tone: "error" }),
              )
            }
          >
            {t("item.refreshMetadata")}
          </MenuItem>
        )}
        {fixes && <MenuItem onSelect={() => setFixing(true)}>{t("item.fixMatch")}</MenuItem>}
      </Menu>
      {adding && (
        <Requested onGone={() => setAdding(false)}>
          <AddToPlaylist itemIds={[item.id]} title={item.title} onClose={() => setAdding(false)} />
        </Requested>
      )}
      {fixing && <MatchDialog item={item} onClose={() => setFixing(false)} />}
    </>
  );
}

function MediaView({ item }: { item: ItemDetail }) {
  const { t } = useTranslation();
  const toggleWatched = useWatchedToggle(item);
  useWatchedKey(toggleWatched);
  const season = item.parents.find((p) => p.kind === "season");
  const resumeMs = item.userData.played ? 0 : item.userData.positionMs;
  const playable = item.files.length > 0;
  const crumbs = crumbsOf(item);
  usePhoneBack(crumbs.length === 0);
  return (
    <Page title={item.title} hideTitle wide crumbs={crumbs}>
      <Hero item={item}>
        {item.kind === "episode" && <p className={s.kicker}>{episodeLabel(season?.indexNumber, item.indexNumber, item.indexNumberEnd)}</p>}
        <Title item={item} />
        {item.originalTitle && item.originalTitle !== item.title && <p className={s.original}>{item.originalTitle}</p>}
        <MetaLine item={item} />
        <div className={s.actions}>
          {playable && <PlayButtons item={item} />}
          <IconButton
            icon={Check}
            label={item.userData.played ? t("item.markUnwatched") : t("item.markWatched")}
            pressed={item.userData.played}
            variant="secondary"
            size="lg"
            onClick={toggleWatched}
            aria-keyshortcuts="W"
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
      {item.kind === "movie" && (
        <div className={s.rows}>
          <SimilarRow item={item} />
        </div>
      )}
      <div className={s.below}>
        <RememberedTechDetails item={item} />
      </div>
    </Page>
  );
}

function SeriesView({ item }: { item: ItemDetail }) {
  const { t } = useTranslation();
  const toggleWatched = useWatchedToggle(item);
  useWatchedKey(toggleWatched);
  const [params, setParams] = useSearchParams();
  const nextEpisode = useNextEpisode(item.id, item.kind === "series").data?.episode ?? null;
  const seasons = useChildren(item.id);
  const list = seasons.data ?? [];
  const wanted = Number(params.get("season"));
  const selected = list.find((x) => x.id === wanted) ?? list.find((x) => x.unplayedCount > 0) ?? list[0];
  usePhoneBack(true);

  return (
    <Page title={item.title} hideTitle wide>
      <Hero item={item}>
        <Title item={item} />
        {item.originalTitle && item.originalTitle !== item.title && <p className={s.original}>{item.originalTitle}</p>}
        <MetaLine item={item} />
        <div className={s.actions}>
          {nextEpisode && (
            <Button asChild variant="primary" size="lg">
              <PlayLink to={`/play/${nextEpisode.id}`} data-nav-entry="">
                <Icon icon={Play} size="lg" />
                {t("player.playNext")}
              </PlayLink>
            </Button>
          )}
          <IconButton
            icon={Check}
            label={isWatched(item) ? t("item.markUnwatched") : t("item.markWatched")}
            pressed={isWatched(item)}
            aria-keyshortcuts="W"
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
          >
            {selected && (
              <TabPanel value={String(selected.id)}>
                <Episodes key={selected.id} season={selected} />
              </TabPanel>
            )}
          </Tabs>
        )}
      </section>
      <div className={s.rows}>
        <SimilarRow item={item} />
      </div>
    </Page>
  );
}

function Episodes({ season }: { season: ItemSummary }) {
  const { t } = useTranslation();
  const episodes = useChildren(season.id);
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
          <Button asChild variant="secondary" size="md">
            <PlayLink to={next.userData.positionMs > 0 ? `/play/${next.id}` : `/play/${next.id}?t=0`}>
              <Icon icon={Play} size="md" />
              {next.userData.positionMs > 0
                ? t("item.resumeEpisode", { episode: episodeLabel(season.indexNumber, next.indexNumber, next.indexNumberEnd) })
                : t("item.playEpisode", { episode: episodeLabel(season.indexNumber, next.indexNumber, next.indexNumberEnd) })}
            </PlayLink>
          </Button>
        </div>
      )}
      <ol className={s.episodeList}>
        {list.map((ep) => (
          <Episode key={ep.id} ep={ep} seasonNumber={season.indexNumber} />
        ))}
      </ol>
    </div>
  );
}

function Episode({ ep, seasonNumber }: { ep: ChildItem; seasonNumber: number | null | undefined }) {
  const { t } = useTranslation();
  const toggleWatched = useWatchedToggle(ep);
  const resume = ep.userData.positionMs > 0 && !ep.userData.played;
  const label = episodeLabel(seasonNumber, ep.indexNumber, ep.indexNumberEnd);
  return (
    <li className={s.episode}>
      <PlayLink
        to={`/play/${ep.id}${resume ? "" : "?t=0"}`}
        className={s.episodeThumb}
        aria-label={resume ? t("item.resumeTitle", { title: `${label} · ${ep.title}` }) : t("item.playTitle", { title: `${label} · ${ep.title}` })}
      >
        <Artwork item={ep} kind="thumb" shape="landscape" width={280} />
        <span className={s.thumbProgress}>
          <ProgressBar value={progressOf(ep)} />
        </span>
      </PlayLink>
      <div className={s.episodeInfo}>
        <h3 className={s.episodeTitle}>
          <Link to={`/item/${ep.id}`}>{ep.title}</Link>
        </h3>
        <p className={s.meta}>
          {joinMeta([label, formatRuntime(ep.runtimeMs), formatCalendarDate(ep.premiereDate), resume && ep.runtimeMs ? formatRemaining(ep.runtimeMs - ep.userData.positionMs) : ""])}
        </p>
        {ep.overview && <p className={s.episodeOverview}>{ep.overview}</p>}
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