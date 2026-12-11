import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import { useCan } from "@/lib/session";
import { Button } from "./Button";
import { EmptyState } from "./States";

/**
 * No libraries yet (DESIGN.md §9, Empty – first run): someone who manages libraries is told how
 * to start and gets Add library; everyone else is told whom to ask.
 */
export function NoLibraries() {
  const { t } = useTranslation();
  const addsLibraries = useCan("manage_libraries");
  return (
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
  );
}
