import { ChevronRight, Film, Tv } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import { useLibraries } from "@/api/queries";
import { Icon } from "@/components/Icon";
import { Page } from "@/components/Page";
import { Delayed, Skeleton } from "@/components/Skeleton";
import { EmptyState, ErrorState } from "@/components/States";
import s from "./Libraries.module.css";

/** Every library, as a list: the phone "Libraries" tab (the sidebar shows them on larger screens). */
export default function Libraries() {
  const { t } = useTranslation();
  const libraries = useLibraries();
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
    </Page>
  );
}
