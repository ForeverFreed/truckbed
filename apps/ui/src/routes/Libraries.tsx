import { ChevronRight, Film, ListFilter, ListVideo, Puzzle, Tv } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import { usePluginPages } from "@/api/extensions";
import { useLibraries, useViews } from "@/api/queries";
import { Icon } from "@/components/Icon";
import { Page, Section } from "@/components/Page";
import { savedQueryParams } from "@/lib/libraryView";
import { Delayed, Skeleton } from "@/components/Skeleton";
import { EmptyState, ErrorState } from "@/components/States";
import { usePlaylistsOn } from "@/lib/session";
import s from "./Libraries.module.css";

/**
 * Every library, your playlists, your smart views and the pages plugins add, as lists: the
 * phone "Libraries" tab (the sidebar shows them on larger screens).
 */
export default function Libraries() {
  const { t } = useTranslation();
  const libraries = useLibraries();
  const views = useViews().data ?? [];
  const playlists = usePlaylistsOn();
  const pluginPages = usePluginPages();
  const libraryName = (id: number) => libraries.data?.find((l) => l.id === id)?.name ?? "";
  return (
    <Page title={t("nav.libraries")}>
      {libraries.error && !libraries.data ? (
        <ErrorState error={libraries.error} onRetry={() => void libraries.refetch()} />
      ) : !libraries.data ? (
        <Delayed>
          <Skeleton className={s.skeleton} />
        </Delayed>
      ) : libraries.data.length === 0 ? (
        <EmptyState title={t("home.noLibrariesTitle")}>{t("home.noLibrariesUser")}</EmptyState>
      ) : (
        <ul className={s.list}>
          {libraries.data.map((lib) => (
            <li key={lib.id}>
              <Link to={`/library/${lib.id}`} className={s.link}>
                <Icon icon={lib.kind === "movies" ? Film : Tv} size="lg" className={s.icon} />
                <span className={s.name}>{lib.name}</span>
                <Icon icon={ChevronRight} size="md" className={s.chevron} />
              </Link>
            </li>
          ))}
        </ul>
      )}
      {playlists && (
        <ul className={s.list}>
          <li>
            <Link to="/playlists" className={s.link}>
              <Icon icon={ListVideo} size="lg" className={s.icon} />
              <span className={s.name}>{t("nav.playlists")}</span>
              <Icon icon={ChevronRight} size="md" className={s.chevron} />
            </Link>
          </li>
        </ul>
      )}
      {views.length > 0 && (
        <Section title={t("views.sidebar")}>
          <ul className={s.list}>
            {views.map((v) => (
              <li key={v.id}>
                <Link to={`/library/${v.libraryId}?${savedQueryParams(v.id, v.query).toString()}`} className={s.link}>
                  <Icon icon={ListFilter} size="lg" className={s.icon} />
                  <span className={s.text}>
                    <span className={s.name}>{v.name}</span>
                    <span className={s.sub}>{t("views.inLibrary", { library: libraryName(v.libraryId) })}</span>
                  </span>
                  <Icon icon={ChevronRight} size="md" className={s.chevron} />
                </Link>
              </li>
            ))}
          </ul>
        </Section>
      )}
      {pluginPages.length > 0 && (
        <Section title={t("nav.pluginPages")}>
          <ul className={s.list}>
            {pluginPages.map((p) => (
              <li key={p.to}>
                <Link to={p.to} className={s.link}>
                  <Icon icon={Puzzle} size="lg" className={s.icon} />
                  <span className={s.text}>
                    <span className={s.name}>{p.title}</span>
                    <span className={s.sub}>{t("pluginPages.from", { plugin: p.pluginName })}</span>
                  </span>
                  <Icon icon={ChevronRight} size="md" className={s.chevron} />
                </Link>
              </li>
            ))}
          </ul>
        </Section>
      )}
    </Page>
  );
}
