import type { Theme, ThemeCatalog, ThemeChoice } from "@truckbed/api-client";
import type { TFunction } from "i18next";
import { useTranslation } from "react-i18next";
import { useThemes, useWearNow } from "@/api/themes";
import { Delayed, SkeletonText } from "@/components/Skeleton";
import { ErrorState } from "@/components/States";
import { fitChoice, ThemeChooser, themeName } from "@/components/ThemePicker";
import { RadioGroup } from "@/components/Toggle";
import shared from "@/styles/shared.module.css";
import s from "./Settings.module.css";
import "@/i18n/themes";

/**
 * My settings → Display → Theme (DESIGN.md §4.2, §11): the server's theme, or one's own where
 * the role allows it, from the themes the role allows. A pick shows at once and saves with the
 * other preferences. `own` is the saved choice, `null` for the server's theme.
 */
export function ThemeSetting({ own, onChange }: { own: ThemeChoice | null; onChange: (own: ThemeChoice | null) => void }) {
  const { t } = useTranslation();
  const catalog = useThemes();
  const wear = useWearNow();
  if (catalog.error && !catalog.data) return <ErrorState error={catalog.error} onRetry={() => void catalog.refetch()} />;
  if (!catalog.data)
    return (
      <Delayed>
        <SkeletonText lines={3} />
      </Delayed>
    );
  const { themes, server, canChoose, allowed } = catalog.data;
  const pickable = themes.filter((theme) => allowed.includes(theme.id));
  if (!canChoose || pickable.length === 0) {
    const why = !canChoose ? serverThemeText(t, catalog.data, "theme.fixedByRole", "theme.fixedByRolePair") : t("theme.noneAllowed");
    return (
      <div id="setting-theme" className={s.prefs}>
        <h2 className={s.prefsTitle}>{t("theme.whose")}</h2>
        <p className={shared.muted}>{why}</p>
      </div>
    );
  }
  // A saved choice the role no longer allows shows as the server's theme: that is what's worn.
  const mine = own && usable(own, pickable) ? own : null;
  const set = (choice: ThemeChoice | null) => {
    wear(choice ?? server, choice ? "user" : "server", themes);
    onChange(choice);
  };
  return (
    <div id="setting-theme" className={s.prefs}>
      <RadioGroup<"server" | "own">
        label={t("theme.whose")}
        value={mine ? "own" : "server"}
        onValueChange={(whose) => set(whose === "own" ? fitChoice(own ?? server, pickable) : null)}
        options={[
          { value: "server", label: serverThemeText(t, catalog.data, "theme.useServer", "theme.useServerPair") },
          { value: "own", label: t("theme.useOwn") },
        ]}
      />
      {mine && <ThemeChooser themes={pickable} value={fitChoice(mine, pickable)} onChange={set} />}
    </div>
  );
}

/** Every theme the choice shows is one of `themes`. */
function usable(choice: ThemeChoice, themes: Theme[]): boolean {
  const has = (id: string) => themes.some((theme) => theme.id === id);
  return choice.matchDevice ? has(choice.darkTheme) && has(choice.lightTheme) : has(choice.theme);
}

/** A sentence naming the server's theme, or its dark and light pair. */
function serverThemeText(
  t: TFunction,
  catalog: ThemeCatalog,
  one: "theme.useServer" | "theme.fixedByRole",
  pair: "theme.useServerPair" | "theme.fixedByRolePair",
): string {
  const name = (id: string) => {
    const theme = catalog.themes.find((x) => x.id === id);
    return theme ? themeName(t, theme) : id;
  };
  const { server } = catalog;
  return server.matchDevice ? t(pair, { dark: name(server.darkTheme), light: name(server.lightTheme) }) : t(one, { name: name(server.theme) });
}
