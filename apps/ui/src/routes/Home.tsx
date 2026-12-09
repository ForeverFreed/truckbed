import type { Library } from "@truckbed/api-client";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import { useLatest, useLibraries, useResume } from "@/api/queries";
import { Button } from "@/components/Button";
import { MediaCard, ResumeCard } from "@/components/MediaCard";
import { Page } from "@/components/Page";
import { PullToRefresh } from "@/components/PullToRefresh";
import { Row, RowItem, rowWidth } from "@/components/Row";
import { Delayed, Skeleton } from "@/components/Skeleton";
import { EmptyState, ErrorState } from "@/components/States";
import { useCan } from "@/lib/session";
import s from "./Home.module.css";

export function Home() {
  const { t } = useTranslation();
  const addsLibraries = useCan("manage_libraries");
  const libraries = useLibraries();
  const resume = useResume();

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
        <EmptyState
          title={t("home.noLibrariesTitle")}
          action={
            addsLibraries && (
              <Button asChild variant="primary">
                <Link to="/admin/libraries?add=1">{t("home.addLibrary")}</Link>
              </Button>
            )
          }
        >
          {addsLibraries ? t("home.noLibrariesAdmin") : t("home.noLibrariesUser")}
        </EmptyState>
      </Page>
    );

  return (
    <Page title={t("nav.home")} hideTitle wide>
      <h1 className="visually-hidden">{t("nav.home")}</h1>
      <PullToRefresh />
      <div className={s.rows}>
        {/* Rows with nothing in them are hidden, never shown empty (DESIGN.md §6.3). */}
        {resume.data && resume.data.length > 0 && (
          <Row title={t("home.continueWatching")} shape="landscape">
            {resume.data.map((item) => (
              <RowItem key={item.id}>
                <ResumeCard item={item} width={rowWidth("landscape")} />
              </RowItem>
            ))}
          </Row>
        )}
        {libraries.data.map((lib) => (
          <LatestRow key={lib.id} library={lib} />
        ))}
      </div>
    </Page>
  );
}

function LatestRow({ library }: { library: Library }) {
  const { t } = useTranslation();
  const latest = useLatest(library.id);
  const title = t("home.recentlyAdded", { library: library.name });
  if (latest.error && !latest.data)
    return (
      <section className={s.rowError} aria-label={title}>
        <ErrorState error={latest.error} title={title} onRetry={() => void latest.refetch()} />
      </section>
    );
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
