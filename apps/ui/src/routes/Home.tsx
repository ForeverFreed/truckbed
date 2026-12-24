import type { ItemSummary, Library } from "@truckbed/api-client";
import { useQueries, type UseQueryResult } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import { latestQuery, useLibraries, useResume } from "@/api/queries";
import { Button } from "@/components/Button";
import { MediaCard, ResumeCard } from "@/components/MediaCard";
import { NoLibraries } from "@/components/NoLibraries";
import { Page } from "@/components/Page";
import { PullToRefresh } from "@/components/PullToRefresh";
import { Row, RowItem, rowWidth } from "@/components/Row";
import { Delayed, Skeleton } from "@/components/Skeleton";
import { EmptyState, ErrorState } from "@/components/States";
import { useCan } from "@/lib/session";
import s from "./Home.module.css";

export function Home() {
  const { t } = useTranslation();
  const libraries = useLibraries();
  const resume = useResume();
  const latest = useQueries({ queries: (libraries.data ?? []).map((lib) => latestQuery(lib.id)) });

  if (libraries.error && !libraries.data)
    return (
      <Page title={t("nav.home")}>
        <ErrorState error={libraries.error} onRetry={() => void libraries.refetch()} page />
      </Page>
    );
  if (!libraries.data)
    return (
      <Page title={t("nav.home")} hideTitle>
        <Delayed>
          <RowsSkeleton />
        </Delayed>
      </Page>
    );
  if (libraries.data.length === 0)
    return (
      <Page title={t("nav.home")}>
        <NoLibraries />
      </Page>
    );

  // Empty rows are hidden, so with every library's row empty the page would be blank: it says
  // that there's nothing once Continue watching has answered too, and until then that it loads.
  const nothingNew = latest.every((row) => row.data?.length === 0);
  if (nothingNew && resume.data?.length === 0)
    return (
      <Page title={t("nav.home")}>
        <PullToRefresh />
        <NothingYet />
      </Page>
    );

  return (
    <Page title={t("nav.home")} hideTitle wide>
      <h1 className="visually-hidden">{t("nav.home")}</h1>
      <PullToRefresh />
      <div className={s.rows}>
        {/* Rows with nothing in them are hidden, never shown empty (DESIGN.md §6.3). */}
        {resume.error && !resume.data && <RowError title={t("home.continueWatching")} row={resume} />}
        {nothingNew && resume.isPending && (
          <Delayed>
            <RowSkeleton />
          </Delayed>
        )}
        {resume.data && resume.data.length > 0 && (
          <Row title={t("home.continueWatching")} shape="landscape">
            {resume.data.map((item) => (
              <RowItem key={item.id}>
                <ResumeCard item={item} width={rowWidth("landscape")} />
              </RowItem>
            ))}
          </Row>
        )}
        {libraries.data.map((lib, i) => {
          const row = latest[i];
          return row && <LatestRow key={lib.id} library={lib} latest={row} />;
        })}
      </div>
    </Page>
  );
}

/** Libraries that hold nothing yet (DESIGN.md §9): whoever manages them can look at the scan. */
function NothingYet() {
  const { t } = useTranslation();
  const scans = useCan("manage_libraries");
  return (
    <EmptyState
      title={t("home.emptyTitle")}
      action={
        scans && (
          <Button asChild variant="secondary">
            <Link to="/admin/activity">{t("home.goToActivity")}</Link>
          </Button>
        )
      }
    >
      {scans ? t("home.emptyAdmin") : t("home.emptyUser")}
    </EmptyState>
  );
}

/** A row that couldn't be loaded, in its place. */
function RowError({ title, row }: { title: string; row: UseQueryResult<ItemSummary[]> }) {
  return (
    <section className={s.rowError} aria-label={title}>
      <ErrorState error={row.error} title={title} onRetry={() => void row.refetch()} />
    </section>
  );
}

function LatestRow({ library, latest }: { library: Library; latest: UseQueryResult<ItemSummary[]> }) {
  const { t } = useTranslation();
  const title = t("home.recentlyAdded", { library: library.name });
  if (latest.error && !latest.data) return <RowError title={title} row={latest} />;
  if (!latest.data)
    return (
      <Delayed>
        <RowSkeleton />
      </Delayed>
    );
  if (latest.data.length === 0) return null;
  return (
    <Row title={title} seeAll={`/library/${library.id}`} shape="poster">
      {latest.data.map((item) => (
        <RowItem key={item.id}>
          <MediaCard item={item} width={rowWidth("poster")} />
        </RowItem>
      ))}
    </Row>
  );
}

function RowSkeleton() {
  return (
    <div className={s.skeletonRow} aria-hidden="true">
      <Skeleton className={s.skeletonTitle} />
      <div className={s.skeletonCards}>
        {Array.from({ length: 8 }, (_, i) => (
          <Skeleton key={i} className={s.skeletonPoster} />
        ))}
      </div>
    </div>
  );
}

function RowsSkeleton() {
  return (
    <div className={s.rows}>
      <RowSkeleton />
      <RowSkeleton />
    </div>
  );
}
