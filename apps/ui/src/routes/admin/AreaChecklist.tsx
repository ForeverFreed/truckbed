import { TriangleAlert } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Icon } from "@/components/Icon";
import { Checkbox } from "@/components/Toggle";
import { SETTINGS_AREAS, useAccess, type SettingsArea } from "@/lib/session";
import shared from "@/styles/shared.module.css";
import s from "./Admin.module.css";
import "@/i18n/admin";

/**
 * The settings areas of the role dialog (DESIGN.md §11): a checkbox per area with what it
 * covers. An area that gives more than its settings says so under it, as part of the checkbox's
 * description; one the signed-in user's own role lacks can't be ticked, and says why.
 */

const LABEL = {
  server: "admin.roles.area.server",
  sign_in: "admin.roles.area.sign_in",
  email: "admin.roles.area.email",
  library: "admin.roles.area.library",
  metadata: "admin.roles.area.metadata",
  transcoding: "admin.roles.area.transcoding",
  playback: "admin.roles.area.playback",
  plugins: "admin.roles.area.plugins",
  metrics: "admin.roles.area.metrics",
  logs: "admin.roles.area.logs",
  notifications: "admin.roles.area.notifications",
  appearance: "admin.roles.area.appearance",
} as const satisfies Record<SettingsArea, string>;

const HELP = {
  server: "admin.roles.areaHelp.server",
  sign_in: "admin.roles.areaHelp.sign_in",
  email: "admin.roles.areaHelp.email",
  library: "admin.roles.areaHelp.library",
  metadata: "admin.roles.areaHelp.metadata",
  transcoding: "admin.roles.areaHelp.transcoding",
  playback: "admin.roles.areaHelp.playback",
  plugins: "admin.roles.areaHelp.plugins",
  metrics: "admin.roles.areaHelp.metrics",
  logs: "admin.roles.areaHelp.logs",
  notifications: "admin.roles.areaHelp.notifications",
  appearance: "admin.roles.areaHelp.appearance",
} as const satisfies Record<SettingsArea, string>;

/** The areas that reach further than their own settings, and how (docs/decisions.md, "Roles and permissions"). */
const REACHES = {
  server: "admin.roles.areaReaches.server",
  sign_in: "admin.roles.areaReaches.resetLinks",
  email: "admin.roles.areaReaches.resetLinks",
  transcoding: "admin.roles.areaReaches.transcoding",
} as const satisfies Partial<Record<SettingsArea, string>>;
const reachOf = (area: SettingsArea) => (area in REACHES ? REACHES[area as keyof typeof REACHES] : null);

/** What an area covers and, where it reaches further, how. */
function AreaHelp({ area }: { area: SettingsArea }) {
  const { t } = useTranslation();
  const reaches = reachOf(area);
  return (
    <>
      {t(HELP[area])}
      {reaches && (
        <span className={s.reaches}>
          <Icon icon={TriangleAlert} size="sm" className={s.reachesIcon} />
          {t(reaches)}
        </span>
      )}
    </>
  );
}

export function AreaChecklist({ value, onChange }: { value: SettingsArea[]; onChange: (area: SettingsArea, on: boolean) => void }) {
  const { t } = useTranslation();
  const can = useAccess();
  return (
    <fieldset className={`${s.paths} ${s.areas}`}>
      <legend className={s.legend}>{t("admin.roles.areas")}</legend>
      <p className={shared.mutedSmall}>{t("admin.roles.areasHelp")}</p>
      {SETTINGS_AREAS.map((area) => {
        const mine = can(area);
        return (
          <Checkbox
            key={area}
            label={t(LABEL[area])}
            description={mine ? <AreaHelp area={area} /> : t("admin.roles.cantGrant")}
            disabled={!mine}
            checked={value.includes(area)}
            onCheckedChange={(on) => onChange(area, on)}
          />
        );
      })}
    </fieldset>
  );
}

/** The built-in Admin role's: every area, and nothing to change. */
export function EveryArea() {
  const { t } = useTranslation();
  return (
    <fieldset className={`${s.paths} ${s.areas}`}>
      <legend className={s.legend}>{t("admin.roles.areas")}</legend>
      <div className={s.everyArea}>
        {SETTINGS_AREAS.map((area) => (
          <Checkbox key={area} label={t(LABEL[area])} disabled checked onCheckedChange={() => undefined} />
        ))}
      </div>
    </fieldset>
  );
}
