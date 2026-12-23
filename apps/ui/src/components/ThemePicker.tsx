import type { Theme, ThemeChoice } from "@truckbed/api-client";
import type { TFunction } from "i18next";
import { Check } from "lucide-react";
import { RadioGroup as RG } from "radix-ui";
import { useTranslation } from "react-i18next";
import { themeProps, type ThemeLook } from "@/lib/theme";
import shared from "@/styles/shared.module.css";
import { Icon } from "./Icon";
import s from "./ThemePicker.module.css";
import { Switch } from "./Toggle";
import "@/i18n/themes";

/**
 * Picking a theme (DESIGN.md §4.2): a card per theme showing its colors, and the choice
 * between one theme and a dark and light pair that follows the device.
 */

/** The built-in themes' names; a theme this UI doesn't know keeps the server's name for it. */
const NAMES = {
  dark: "theme.name.dark",
  light: "theme.name.light",
  graphite: "theme.name.graphite",
  midnight: "theme.name.midnight",
  paper: "theme.name.paper",
  fjord: "theme.name.fjord",
  forest: "theme.name.forest",
  amber: "theme.name.amber",
  aurora: "theme.name.aurora",
  ember: "theme.name.ember",
  starfield: "theme.name.starfield",
} as const;

export function themeName(t: TFunction, theme: Pick<Theme, "id" | "name" | "builtin">): string {
  const key = theme.builtin && Object.prototype.hasOwnProperty.call(NAMES, theme.id) ? NAMES[theme.id as keyof typeof NAMES] : undefined;
  return key ? t(key) : theme.name;
}

/** A theme's colors as a small picture of the app: side bar, text, cards and the accent. */
export function ThemeSwatch({ theme }: { theme: ThemeLook }) {
  return (
    <span className={s.swatch} {...themeProps(theme)} aria-hidden="true">
      <span className={s.side} />
      <span className={s.body}>
        <span className={s.title} />
        <span className={s.line} />
        <span className={s.tiles}>
          <span className={s.tile} />
          <span className={s.tile} />
          <span className={s.tile} />
        </span>
        <span className={s.accent} />
      </span>
    </span>
  );
}

/** One theme out of a list, as cards (Radix RadioGroup). */
function ThemePicker({
  label,
  themes,
  value,
  onValueChange,
}: {
  label: string;
  themes: Theme[];
  value: string;
  onValueChange: (id: string) => void;
}) {
  const { t } = useTranslation();
  return (
    <fieldset className={s.group}>
      <legend className={s.legend}>{label}</legend>
      <RG.Root className={s.cards} value={value} onValueChange={onValueChange}>
        {themes.map((theme) => (
          <RG.Item key={theme.id} value={theme.id} className={s.card} data-theme-card={theme.id}>
            <ThemeSwatch theme={theme} />
            <span className={s.caption}>
              <span className={s.name}>{themeName(t, theme)}</span>
              {theme.animated && <span className={s.note}>{t("theme.animated")}</span>}
              {!theme.builtin && <span className={s.note}>{t("theme.custom")}</span>}
            </span>
            <RG.Indicator className={s.picked}>
              <Icon icon={Check} size="sm" />
            </RG.Indicator>
          </RG.Item>
        ))}
      </RG.Root>
    </fieldset>
  );
}

/** A choice whose themes are all in `themes`: what's missing is replaced by the first that fits. */
export function fitChoice(choice: ThemeChoice, themes: Theme[]): ThemeChoice {
  const pick = (id: string, from: Theme[]) => (from.some((theme) => theme.id === id) ? id : (from[0]?.id ?? id));
  const dark = themes.filter((theme) => theme.scheme === "dark");
  const light = themes.filter((theme) => theme.scheme === "light");
  return {
    matchDevice: choice.matchDevice && dark.length > 0 && light.length > 0,
    theme: pick(choice.theme, themes),
    // A pair that was never set up starts from the single theme, on the side it belongs to.
    darkTheme: pick(dark.some((theme) => theme.id === choice.darkTheme) ? choice.darkTheme : choice.theme, dark),
    lightTheme: pick(light.some((theme) => theme.id === choice.lightTheme) ? choice.lightTheme : choice.theme, light),
  };
}

/**
 * One theme, or a dark and a light one that follow the device. `themes` are the ones that can
 * be picked; `value` must already fit them (`fitChoice`).
 */
export function ThemeChooser({ themes, value, onChange }: { themes: Theme[]; value: ThemeChoice; onChange: (choice: ThemeChoice) => void }) {
  const { t } = useTranslation();
  const dark = themes.filter((theme) => theme.scheme === "dark");
  const light = themes.filter((theme) => theme.scheme === "light");
  const canPair = dark.length > 0 && light.length > 0;
  return (
    <div className={s.chooser}>
      <Switch
        label={t("theme.matchDevice")}
        description={canPair ? t("theme.matchDeviceHelp") : t("theme.matchDeviceNeedsBoth")}
        checked={value.matchDevice}
        disabled={!canPair}
        onCheckedChange={(matchDevice) => onChange({ ...value, matchDevice })}
      />
      {value.matchDevice ? (
        <>
          <ThemePicker label={t("theme.pickDark")} themes={dark} value={value.darkTheme} onValueChange={(darkTheme) => onChange({ ...value, darkTheme })} />
          <ThemePicker label={t("theme.pickLight")} themes={light} value={value.lightTheme} onValueChange={(lightTheme) => onChange({ ...value, lightTheme })} />
        </>
      ) : (
        <ThemePicker label={t("theme.pick")} themes={themes} value={value.theme} onValueChange={(theme) => onChange({ ...value, theme })} />
      )}
      {themes.some((theme) => theme.animated) && <p className={shared.mutedSmall}>{t("theme.animatedHelp")}</p>}
    </div>
  );
}
