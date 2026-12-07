import type { LanguageDefaults, SubtitleMode } from "@truckbed/api-client";
import { useTranslation } from "react-i18next";
import { Field } from "@/components/Field";
import { Select, type SelectOption } from "@/components/Select";
import { RadioGroup } from "@/components/Toggle";
import { languageName } from "@/lib/format";
import { OFFERED_LANGUAGES } from "@/lib/languages";
import "@/i18n/languages";

/**
 * Default audio and subtitle languages (DESIGN.md §11; docs/decisions.md, "Default audio and
 * subtitle languages"): My settings → Playback and the role dialog. Each field may be unset:
 * on an account that means the role's default, which `role` names; on a role (`role` left out)
 * it means no default.
 */

/** No default language and no subtitle mode. */
export const NO_LANGUAGES: LanguageDefaults = { audioLanguage: null, subtitleLanguage: null, subtitleMode: null };

/** Radix Select takes no empty value. */
const UNSET = "default";

const MODES = ["off", "always", "audio_differs"] as const satisfies readonly SubtitleMode[];
const MODE_LABEL = {
  off: "languages.modeOff",
  always: "languages.modeAlways",
  audio_differs: "languages.modeAudioDiffers",
} as const satisfies Record<SubtitleMode, string>;

export function LanguageDefaultsFields({
  value,
  onChange,
  role,
}: {
  value: LanguageDefaults;
  onChange: (next: LanguageDefaults) => void;
  /** An account's: what its role sets. */
  role?: LanguageDefaults;
}) {
  const { t } = useTranslation();
  const unsetLabel = (inherited: string | null | undefined) =>
    !role ? t("languages.noDefault") : inherited ? t("languages.roleDefault", { value: inherited }) : t("languages.roleNone");

  const languageOptions = (current: string | null | undefined, inherited: string | null | undefined): SelectOption[] => {
    const codes = new Set(OFFERED_LANGUAGES);
    // A saved code outside the list stays pickable.
    if (current) codes.add(current);
    const named = [...codes].map((code) => ({ value: code, label: languageName(code) })).sort((a, b) => a.label.localeCompare(b.label));
    return [{ value: UNSET, label: unsetLabel(inherited ? languageName(inherited) : null) }, ...named];
  };

  const subtitleLanguage = value.subtitleLanguage ?? role?.subtitleLanguage;
  const mode = value.subtitleMode ?? role?.subtitleMode;
  const needsLanguage = mode === "audio_differs" && !subtitleLanguage;

  return (
    <>
      <div id="setting-audio-language">
        <Field label={t("me.audioLanguage")} helper={t("me.audioLanguageHelp")}>
          {(p) => (
            <Select
              {...p}
              value={value.audioLanguage ?? UNSET}
              onValueChange={(v) => onChange({ ...value, audioLanguage: v === UNSET ? null : v })}
              options={languageOptions(value.audioLanguage, role?.audioLanguage)}
            />
          )}
        </Field>
      </div>
      <div id="setting-subtitle-mode">
        <RadioGroup<SubtitleMode | typeof UNSET>
          label={t("me.subtitleMode")}
          value={value.subtitleMode ?? UNSET}
          onValueChange={(v) => onChange({ ...value, subtitleMode: v === UNSET ? null : v })}
          options={[
            { value: UNSET, label: unsetLabel(role?.subtitleMode ? t(MODE_LABEL[role.subtitleMode]) : null), description: role ? undefined : t("languages.noModeHelp") },
            ...MODES.map((m) => ({
              value: m,
              label: t(MODE_LABEL[m]),
              description: m === "off" ? t("languages.modeOffHelp") : m === "audio_differs" && needsLanguage ? t("languages.needsLanguage") : undefined,
            })),
          ]}
        />
      </div>
      <div id="setting-subtitle-language">
        <Field label={t("me.subtitleLanguage")} helper={t("me.subtitleLanguageHelp")}>
          {(p) => (
            <Select
              {...p}
              value={value.subtitleLanguage ?? UNSET}
              onValueChange={(v) => onChange({ ...value, subtitleLanguage: v === UNSET ? null : v })}
              options={languageOptions(value.subtitleLanguage, role?.subtitleLanguage)}
            />
          )}
        </Field>
      </div>
    </>
  );
}
