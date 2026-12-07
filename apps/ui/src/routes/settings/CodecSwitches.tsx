import type { HardwareInfo } from "@truckbed/api-client";
import { useId } from "react";
import { useTranslation } from "react-i18next";
import { Switch } from "@/components/Toggle";
import { codecName } from "@/lib/format";
import { sameValue } from "@/lib/settingsSchema";
import shared from "@/styles/shared.module.css";
import s from "./Settings.module.css";
import "@/i18n/admin";

type CodecSwitch = HardwareInfo["decodeCodecs"][number];

/** The settings that list the codecs a graphics card doesn't decode or encode, by key. */
const CODEC_SETTINGS = { hardware_decode_off: "decode", hardware_encode_off: "encode" } as const;
type CodecSettingKey = keyof typeof CODEC_SETTINGS;

export const isCodecSetting = (key: string): key is CodecSettingKey => key in CODEC_SETTINGS;

/** A codec list setting's value as a list (empty when unset). */
export const codecList = (v: unknown): string[] => (Array.isArray(v) ? v.filter((c): c is string => typeof c === "string") : []);

/** "Default: every codec on", for a codec list setting's quiet line. */
export function CodecDefault() {
  const { t } = useTranslation();
  return <span>{t("admin.settings.codecsDefault")}</span>;
}

/**
 * A codec list setting (`transcoding.hardware_decode_off` / `hardware_encode_off`) as one
 * switch per codec the hardware report lists (DESIGN.md §11). The setting stores what is off,
 * so a switch that's on is a codec missing from the list. A codec the card can't do, or every
 * codec while no card is in use, is a disabled switch that says why. Codecs in the list that
 * the report doesn't name (a config file from another machine) are kept.
 */
export function CodecSwitches({
  setting,
  title,
  description,
  codecs,
  value,
  saved,
  disabled,
  allOnCpu,
  onChange,
}: {
  setting: CodecSettingKey;
  title: string;
  description?: string;
  codecs: CodecSwitch[];
  /** The list as edited. */
  value: unknown;
  /** The list as saved: toggling back to it gives this exact value, so the field isn't unsaved. */
  saved: unknown;
  disabled: boolean;
  /** Encoding on the card is turned off (as edited), so the processor decodes everything. */
  allOnCpu?: boolean;
  onChange: (off: string[]) => void;
}) {
  const { t } = useTranslation();
  const id = useId();
  const off = codecList(value);
  const decode = CODEC_SETTINGS[setting] === "decode";

  const toggle = (codec: string, on: boolean) => {
    const next = on ? off.filter((c) => c !== codec) : [...off, codec];
    const before = codecList(saved);
    onChange(sameValue([...next].sort(), [...before].sort()) ? before : next);
  };

  const why = (c: CodecSwitch): string => {
    if (c.unavailable === "noGpu") return t("admin.settings.codecNoGpu");
    if (c.unavailable === "unsupported") return decode ? t("admin.settings.codecCantDecode") : t("admin.settings.codecCantEncode");
    return decode && c.bitDepth ? t("admin.settings.codecDepth", { depth: c.bitDepth }) : "";
  };

  return (
    <fieldset className={s.codecs} aria-describedby={description ? `${id}-d` : undefined}>
      <legend className={s.codecsTitle}>{title}</legend>
      {description && (
        <p id={`${id}-d`} className={s.codecsHelp}>
          {description}
        </p>
      )}
      {allOnCpu && <p className={shared.mutedSmall}>{t("admin.settings.decodeAllOnCpu")}</p>}
      <div className={s.codecList}>
        {codecs.map((c) => (
          <Switch
            key={c.codec}
            label={codecName(c.codec)}
            description={why(c) || undefined}
            checked={!c.unavailable && !off.includes(c.codec)}
            disabled={disabled || Boolean(c.unavailable)}
            onCheckedChange={(on) => toggle(c.codec, on)}
          />
        ))}
      </div>
    </fieldset>
  );
}
