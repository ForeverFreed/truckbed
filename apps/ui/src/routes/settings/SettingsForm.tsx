import type { HardwareInfo } from "@truckbed/api-client";
import { useEffect, useRef, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { useSearchParams } from "react-router";
import { isApiError } from "@/api/client";
import { usePreferences, useSaveSettings, useSettings, useUpdatePreferences } from "@/api/queries";
import { Badge } from "@/components/Badge";
import { Button } from "@/components/Button";
import { ConfirmDialog, Dialog } from "@/components/Dialog";
import { Disclosure } from "@/components/Disclosure";
import { Field, FormError, TextArea, TextInput } from "@/components/Field";
import { Section } from "@/components/Page";
import { Select } from "@/components/Select";
import { Delayed, SkeletonText } from "@/components/Skeleton";
import { SpokenLabel } from "@/components/SpokenLabel";
import { ErrorState } from "@/components/States";
import { toast } from "@/components/Toast";
import { Switch } from "@/components/Toggle";
import { i18n } from "@/i18n";
import { cx } from "@/lib/cx";
import { errorDetail, errorText } from "@/lib/errors";
import { useAccess } from "@/lib/session";
import { useLeaveGuard } from "@/lib/useBackToClose";
import {
  choicesOf,
  isNullable,
  isNumeric,
  managedFields,
  MASK,
  sameValue,
  typesOf,
  type FieldSchema,
  type SettingField,
} from "@/lib/settingsSchema";
import shared from "@/styles/shared.module.css";
import "@/i18n/admin";
import { CodecDefault, codecList, CodecSwitches, isCodecSetting } from "./CodecSwitches";
import s from "./Settings.module.css";

/** A list of strings (e.g. trusted proxies), edited one per line. */
const isList = (f: FieldSchema) => typesOf(f).includes("array");

/** The ids of the settings that say where a secret is sent. */
const placesOf = (f: SettingField) => (f.schema["x-secret-for"] ?? []).map((key) => `${f.section}.${key}`);

type Draft = Record<string, unknown>;
/** The transcoding hardware report, for the codec switches; `"loading"` while it's on its way. */
type Hardware = HardwareInfo | "loading";
/** Radix Select can't use "" as a value. */
const UNSET = "__unset__";

/** Saves one section's values with `If-Match: version`; what the server answers afterwards. */
export type SaveSection = (section: string, values: Record<string, unknown>, version: string) => Promise<{ versions: Record<string, string>; restartRequired?: boolean }>;

/**
 * Server settings for one page, generated from the schema (DESIGN.md §11, §6.5): every field
 * the signed-in user manages in the page's category, and nothing when there is none. Common
 * options first, the rest in a collapsed Advanced section (remembered per page). Explicit save
 * from a sticky bar; leaving with unsaved changes asks first.
 */
export function SettingsForm({
  category,
  page,
  title,
  renderNodes = [],
  hardware,
  sectionActions,
}: {
  category: string;
  /** Page id, for the remembered Advanced state. */
  page: string;
  /** Section heading when the form shares its page with other content. */
  title?: string;
  /** GPU device nodes the server sees (the Graphics card device picker). */
  renderNodes?: string[];
  /** What the graphics card can do (the codec switches). Without it they are plain lists. */
  hardware?: Hardware;
  /** Extra controls under a section's heading, by section key (e.g. "Send test email" for `email`). */
  sectionActions?: Record<string, ReactNode>;
}) {
  const can = useAccess();
  const settings = useSettings();
  const save = useSaveSettings();
  if (!can("any_area")) return null;
  if (settings.error && !settings.data) return <ErrorState error={settings.error} onRetry={() => void settings.refetch()} />;
  if (!settings.data)
    return (
      <Delayed>
        <SkeletonText lines={6} />
      </Delayed>
    );
  const fields = managedFields(settings.data, can).filter((f) => f.category === category);
  if (fields.length === 0) return null;
  const form = (
    <SchemaForm
      values={settings.data.values}
      versions={settings.data.versions}
      save={(section, values, version) => save.mutateAsync({ section, values, version })}
      fields={fields}
      page={page}
      renderNodes={renderNodes}
      hardware={hardware}
      sectionActions={sectionActions}
      onReload={() => void settings.refetch()}
    />
  );
  return title ? (
    <Section title={title} id={`settings-${page}`}>
      {form}
    </Section>
  ) : (
    form
  );
}

/** The value to save for what's in the draft: numbers parsed, lists split into lines, empty optional values `null`. */
function toValue(f: SettingField, v: unknown): unknown {
  if (v === null) return null;
  if (isList(f.schema) && typeof v === "string")
    return v
      .split("\n")
      .map((line) => line.trim())
      .filter(Boolean);
  if (isNumeric(f.schema) && typeof v === "string") {
    const raw = v.trim();
    if (raw === "") return isNullable(f.schema) ? null : v;
    const n = Number(raw);
    return Number.isFinite(n) ? n : v;
  }
  if (typeof v === "string" && v === "" && isNullable(f.schema)) return null;
  return v;
}

/**
 * The form itself, for any schema-described settings: the server's (above) or a plugin's
 * (Server → Plugins → a plugin). `values` and `versions` are by section.
 */
export function SchemaForm({
  values,
  versions: initialVersions,
  save,
  savedText,
  fields,
  page,
  renderNodes = [],
  hardware,
  sectionActions,
  onReload,
}: {
  values: Record<string, Record<string, unknown>>;
  versions: Record<string, string>;
  save: SaveSection;
  /** The toast after saving (default: "Settings saved"). */
  savedText?: string;
  fields: SettingField[];
  page: string;
  renderNodes?: string[];
  hardware?: Hardware;
  sectionActions?: Record<string, ReactNode>;
  onReload: () => void;
}) {
  const { t } = useTranslation();
  const savedOf = (f: SettingField) => values[f.section]?.[f.key] ?? null;
  const [draft, setDraft] = useState<Draft>({});
  const [errors, setErrors] = useState<Record<string, string>>({});
  const invalid = Object.keys(errors).length;
  const [failure, setFailure] = useState<unknown>(null);
  const [conflict, setConflict] = useState<string[]>([]);
  const [saving, setSaving] = useState(false);
  const [params] = useSearchParams();
  const focused = fields.find((f) => f.id === params.get("field"));

  // Advanced: collapsed by default, remembered per page (DESIGN.md §2.3); a search hit inside opens it.
  const prefs = usePreferences().data;
  const { update } = useUpdatePreferences();
  const advKey = `settings.${page}.advanced`;
  const [localOpen, setLocalOpen] = useState<boolean | null>(null);
  const advancedOpen = localOpen ?? (Boolean(prefs?.disclosure[advKey]) || Boolean(focused?.advanced));

  const dirtyIds = Object.keys(draft);
  const dirty = dirtyIds.length > 0;
  const byId = new Map(fields.map((f) => [f.id, f]));
  const restartNote = dirtyIds.some((id) => byId.get(id)?.restart);

  // Leaving with unsaved changes asks first (§6.5): links, Back, and closing the tab.
  const guard = useLeaveGuard(dirty);

  const valueOf = (f: SettingField) => {
    if (f.id in draft) {
      const v = draft[f.id];
      return v === null ? (f.secret ? null : (f.schema.default ?? null)) : v;
    }
    const saved = savedOf(f);
    return f.secret ? null : saved;
  };

  /** The titles of the edited settings a secret is sent by (`x-secret-for`). */
  const movers = (f: SettingField): string[] => (f.secret && savedOf(f) === MASK ? placesOf(f).flatMap((id) => (id in draft ? [byId.get(id)?.title ?? id] : [])) : []);
  /** The same, while the secret hasn't been entered again. */
  const movedBy = (f: SettingField): string[] => (f.id in draft ? [] : movers(f));

  const set = (f: SettingField, v: unknown) => {
    setFailure(null);
    setErrors((e) => {
      // Its own error, and that of a secret sent where this setting says.
      const answered = fields.filter((x) => x.id in e && (x.id === f.id || placesOf(x).includes(f.id)));
      return answered.length ? Object.fromEntries(Object.entries(e).filter(([id]) => !answered.some((x) => x.id === id))) : e;
    });
    setDraft((d) => {
      const next = { ...d };
      const saved = savedOf(f);
      let unchanged: boolean;
      // With an error, the server has a secret saved that this page didn't know of: `null` removes it.
      if (f.secret) unchanged = v === "" || (v === null && saved === null && !(f.id in errors));
      else {
        const value = toValue(f, v);
        unchanged = sameValue(value === null ? (f.schema.default ?? null) : value, saved);
      }
      if (unchanged) delete next[f.id];
      else next[f.id] = v;
      // A secret the environment sets is only typed to confirm a move: taken back, it goes too.
      for (const x of fields) if (x.fromEnv && placesOf(x).includes(f.id) && !placesOf(x).some((id) => id in next)) delete next[x.id];
      return next;
    });
  };
  /** What a secret that has to be entered says: one the environment sets can only be confirmed. */
  const secretError = (f: SettingField, sent = false) =>
    t(f.fromEnv ? (sent ? "admin.settings.secretFromEnvWrong" : "admin.settings.secretFromEnvRequired") : "admin.settings.secretRequired");

  const validate = (f: SettingField, v: unknown): string | null => {
    if (!isNumeric(f.schema)) return null;
    const value = toValue(f, v);
    if (value === null) return null;
    if (typeof value !== "number") return t("settings.enterNumber");
    if (typesOf(f.schema).includes("integer") && !Number.isInteger(value)) return t("settings.wholeNumber");
    const { minimum: min, maximum: max } = f.schema;
    if ((min !== undefined && value < min) || (max !== undefined && value > max)) {
      if (min !== undefined && max !== undefined) return t("settings.between", { min, max });
      return min !== undefined ? t("settings.atLeast", { min }) : t("settings.atMost", { max: max ?? 0 });
    }
    return null;
  };

  const blur = (f: SettingField) => {
    if (!(f.id in draft)) return;
    const err = validate(f, draft[f.id]);
    if (err) setErrors((e) => ({ ...e, [f.id]: err }));
  };

  // Each refused save leads to the first field to fix, once Advanced is open if that's where it is.
  const formRef = useRef<HTMLFormElement>(null);
  const [refused, setRefused] = useState(0);
  useEffect(() => {
    if (refused) formRef.current?.querySelector<HTMLElement>('[aria-invalid="true"]')?.focus();
  }, [refused]);
  const leadTo = (ids: string[]) => {
    // Opened to show the value, not because the viewer wants it open: not remembered.
    if (ids.some((id) => byId.get(id)?.advanced)) setLocalOpen(true);
    setRefused((n) => n + 1);
  };

  const discard = () => {
    setDraft({});
    setErrors({});
    setFailure(null);
  };

  const submit = async (force: string[] = []) => {
    const found: Record<string, string> = {};
    for (const id of dirtyIds) {
      const f = byId.get(id);
      const err = f && validate(f, draft[id]);
      if (err) found[id] = err;
    }
    for (const f of fields) if (movedBy(f).length) found[f.id] = secretError(f);
    setErrors(found);
    if (Object.keys(found).length) return leadTo(Object.keys(found));
    const sections = new Map<string, Record<string, unknown>>();
    for (const id of dirtyIds) {
      const f = byId.get(id)!;
      const body = sections.get(f.section) ?? {};
      body[f.key] = toValue(f, draft[id]);
      sections.set(f.section, body);
    }
    setSaving(true);
    setFailure(null);
    const conflicts: string[] = [];
    const wanted: Record<string, string> = {};
    let latest: Awaited<ReturnType<SaveSection>> | null = null;
    let versions = initialVersions;
    try {
      for (const [section, body] of sections) {
        try {
          latest = await save(section, body, force.includes(section) ? "*" : (versions[section] ?? "*"));
          versions = latest.versions;
          // Saved: these fields aren't unsaved any more (input elsewhere stays).
          setDraft((d) => Object.fromEntries(Object.entries(d).filter(([id]) => byId.get(id)?.section !== section)));
        } catch (e) {
          // The server has a secret saved that this page didn't know of and wants it again, or
          // what was typed isn't what the environment sets.
          const secret =
            isApiError(e, 400) && e.code === "secret_required"
              ? fields.find((f) => f.section === section && f.secret && placesOf(f).length > 0 && (f.fromEnv || !(f.key in body)))
              : undefined;
          if (isApiError(e, 412)) conflicts.push(section);
          else if (secret) wanted[secret.id] = secretError(secret, secret.key in body);
          else throw e;
        }
      }
    } catch (e) {
      setFailure(e);
    } finally {
      setSaving(false);
    }
    const asked = Object.keys(wanted);
    if (asked.length) {
      setErrors(wanted);
      leadTo(asked);
    }
    if (conflicts.length) setConflict(conflicts);
    else if (latest && !asked.length) toast({ title: latest.restartRequired ? t("settings.savedRestart") : (savedText ?? t("settings.saved")) });
  };

  // With H.264 encoding on the card turned off, the processor decodes everything too.
  const encodeOff = byId.get("transcoding.hardware_encode_off");
  const cardEncodes = !encodeOff || !codecList(valueOf(encodeOff)).includes("h264");

  const common = fields.filter((f) => !f.advanced);
  const advanced = fields.filter((f) => f.advanced);
  const row = (f: SettingField) => (
    <SettingRow
      key={f.id}
      field={f}
      value={valueOf(f)}
      draftValue={draft[f.id]}
      inDraft={f.id in draft}
      saved={savedOf(f)}
      error={errors[f.id]}
      movedBy={movedBy(f)}
      confirming={f.fromEnv && movers(f).length > 0}
      renderNodes={renderNodes}
      hardware={hardware}
      cardEncodes={cardEncodes}
      onChange={(v) => set(f, v)}
      onBlur={() => blur(f)}
    />
  );
  const sectionTitleOf = (section: string) => fields.find((f) => f.section === section)?.sectionTitle ?? section;
  const grouped = (list: SettingField[]) => {
    const sections = [...new Set(list.map((f) => f.section))];
    // A page that shares its category between sections names each one, also when the user
    // manages only one of them.
    if (!sectionActions && new Set(fields.map((f) => f.section)).size <= 1) return <div className={s.fields}>{list.map(row)}</div>;
    return sections.map((sec) => (
      <div key={sec} className={s.fields}>
        <div className={s.sectionHead}>
          <h3 className={s.sectionTitle}>{sectionTitleOf(sec)}</h3>
          {sectionActions?.[sec]}
        </div>
        {list.filter((f) => f.section === sec).map(row)}
      </div>
    ));
  };
  const conflictNames = conflict.map(sectionTitleOf).join(", ");

  return (
    <form
      ref={formRef}
      className={s.form}
      noValidate
      onSubmit={(e) => {
        e.preventDefault();
        void submit();
      }}
    >
      {common.length > 0 && grouped(common)}
      {advanced.length > 0 && (
        <Disclosure
          summary={t("settings.advanced")}
          open={advancedOpen}
          onOpenChange={(open) => {
            setLocalOpen(open);
            update((p) => ({ ...p, disclosure: { ...p.disclosure, [advKey]: open } }));
          }}
        >
          <div className={s.advancedBody}>{grouped(advanced)}</div>
        </Disclosure>
      )}
      {dirty && (
        <div className={s.saveBar} role="region" aria-label={t("settings.unsavedRegion")}>
          <div className={s.saveText}>
            <span className={s.saveCount} role="status">
              {t("settings.unsaved", { count: dirtyIds.length })}
            </span>
            <span className={cx(s.saveInvalid, shared.live)} role="status">
              {invalid > 0 && t("settings.needFixing", { count: invalid })}
            </span>
            {restartNote && <span className={s.saveNote}>{t("settings.someNeedRestart")}</span>}
            {failure !== null && <FormError>{failureText(failure)}</FormError>}
          </div>
          <div className={s.saveActions}>
            <Button variant="ghost" onClick={discard} disabled={saving}>
              {t("settings.discard")}
            </Button>
            <Button type="submit" variant="primary" loading={saving}>
              {t("common.save")}
            </Button>
          </div>
        </div>
      )}
      <Dialog
        open={conflict.length > 0}
        onOpenChange={(o) => !o && setConflict([])}
        title={t("settings.conflictTitle")}
        description={t("settings.conflictBody", { sections: conflictNames })}
        footer={
          <>
            <Button
              onClick={() => {
                setConflict([]);
                discard();
                onReload();
              }}
            >
              {t("settings.loadTheirs")}
            </Button>
            <Button
              variant="primary"
              loading={saving}
              onClick={() => {
                const force = conflict;
                setConflict([]);
                void submit(force);
              }}
            >
              {t("settings.saveMine")}
            </Button>
          </>
        }
      />
      <ConfirmDialog
        open={guard.pending}
        onOpenChange={(o) => !o && guard.stay()}
        history={false}
        title={t("settings.leaveTitle")}
        consequence={t("settings.leaveBody", { count: dirtyIds.length })}
        cancelLabel={t("settings.keepEditing")}
        confirmLabel={t("settings.leave")}
        onConfirm={guard.proceed}
      />
    </form>
  );
}

/** Plain words for a failed save; for 400s the server's message, which names the problem. */
function failureText(e: unknown): ReactNode {
  if (isApiError(e, 400)) return `${i18n.t("settings.notSaved")} ${e.message}`;
  return `${errorText(e)} ${errorDetail(e) ?? ""}`.trim();
}

function formatValue(v: unknown, t: (k: "settings.on" | "settings.off" | "settings.notSet") => string): string {
  if (v === null || v === undefined || v === "") return t("settings.notSet");
  if (typeof v === "boolean") return v ? t("settings.on") : t("settings.off");
  if (Array.isArray(v)) return v.length ? v.join(", ") : t("settings.notSet");
  return typeof v === "string" || typeof v === "number" ? String(v) : JSON.stringify(v);
}

function SettingRow({
  field: f,
  value,
  draftValue,
  inDraft,
  saved,
  error,
  movedBy,
  confirming,
  renderNodes,
  hardware,
  cardEncodes,
  onChange,
  onBlur,
}: {
  field: SettingField;
  value: unknown;
  draftValue: unknown;
  inDraft: boolean;
  saved: unknown;
  error?: string;
  /** For a saved secret: the edited settings that now send it somewhere else. */
  movedBy: string[];
  /** A secret the environment sets, to type as it is set there: its place was edited. */
  confirming: boolean;
  renderNodes: string[];
  hardware?: Hardware;
  /** H.264 encoding on the graphics card is on, as edited. */
  cardEncodes: boolean;
  onChange: (v: unknown) => void;
  onBlur: () => void;
}) {
  const { t } = useTranslation();
  const schema = f.schema;
  const types = typesOf(schema);
  const choices = choicesOf(schema);
  // What the environment sets is read-only, but for confirming a secret it sets.
  const disabled = f.fromEnv && !confirming;
  const def = schema.default ?? null;
  const secretSaved = f.secret && (inDraft ? draftValue !== null && draftValue !== "" : saved === MASK);
  // A secret to enter again, or to remove (a secret's only error).
  const asked = f.secret && (movedBy.length > 0 || error !== undefined);
  const atDefault = f.secret ? !secretSaved : sameValue(toValue(f, value), def);
  const description = schema.description;

  // A codec list as switches, when the hardware report says which (a plain list without it).
  const codecSetting = isCodecSetting(f.key) ? f.key : null;
  const card = codecSetting ? hardware : undefined;
  let control: ReactNode;
  if (card === "loading") {
    control = <SkeletonText lines={3} />;
  } else if (codecSetting && card) {
    const decode = codecSetting === "hardware_decode_off";
    control = (
      <CodecSwitches
        setting={codecSetting}
        title={f.title}
        description={description}
        codecs={decode ? card.decodeCodecs : card.encodeCodecs}
        value={value}
        saved={saved}
        disabled={disabled}
        allOnCpu={decode && !cardEncodes && Boolean(card.gpu)}
        onChange={onChange}
      />
    );
  } else if (types.includes("boolean")) {
    control = <Switch label={f.title} description={description} checked={value === true} disabled={disabled} onCheckedChange={onChange} />;
  } else {
    control = (
      <Field
        label={f.title}
        helper={
          movedBy.length > 0 ? (
            t(f.fromEnv ? "admin.settings.secretFromEnvMoved" : "admin.settings.secretMoved", { places: movedBy.join(", ") })
          ) : f.secret && saved === MASK && !inDraft ? (
            <>
              {description} {t("settings.secretSaved")}
            </>
          ) : (
            <>
              {description}
              {isList(schema) && ` ${t("settings.onePerLine")}`}
            </>
          )
        }
        error={error}
      >
        {(p) => {
          if (schema["x-picker"] === "graphics-card") {
            const nodes = [...new Set([...renderNodes, ...(typeof value === "string" && value ? [value] : [])])];
            return (
              <div className={s.input}>
                <Select
                  id={p.id}
                  aria-describedby={p["aria-describedby"]}
                  disabled={disabled}
                  value={typeof value === "string" && value ? value : UNSET}
                  onValueChange={(v) => onChange(v === UNSET ? null : v)}
                  options={[{ value: UNSET, label: t("settings.firstGpu") }, ...nodes.map((n) => ({ value: n, label: n }))]}
                />
              </div>
            );
          }
          if (choices) {
            const options = choices.map((c) => ({ value: c.value, label: c.label, description: c.description }));
            if (isNullable(schema)) options.unshift({ value: UNSET, label: t("settings.notSet"), description: undefined });
            return (
              <div className={s.input}>
                <Select
                  id={p.id}
                  aria-describedby={p["aria-describedby"]}
                  disabled={disabled}
                  value={typeof value === "string" ? value : UNSET}
                  onValueChange={(v) => onChange(v === UNSET ? null : v)}
                  options={options}
                />
              </div>
            );
          }
          if (isList(schema))
            // A list of strings (trusted proxies): one per line.
            return (
              <TextArea
                {...p}
                className={s.input}
                mono
                rows={Math.min(8, Math.max(3, (Array.isArray(value) ? value.length : (typeof value === "string" ? value : "").split("\n").length) + 1))}
                spellCheck={false}
                value={Array.isArray(value) ? value.join("\n") : typeof value === "string" ? value : ""}
                disabled={disabled}
                onChange={(e) => onChange(e.target.value)}
              />
            );
          if (isNumeric(schema))
            return (
              <TextInput
                {...p}
                className={s.input}
                type="number"
                inputMode={types.includes("integer") ? "numeric" : "decimal"}
                min={schema.minimum}
                max={schema.maximum}
                step={types.includes("integer") ? 1 : "any"}
                value={typeof value === "number" || typeof value === "string" ? String(value) : ""}
                placeholder={isNullable(schema) ? t("settings.notSet") : undefined}
                disabled={disabled}
                onChange={(e) => onChange(e.target.value)}
                onBlur={onBlur}
              />
            );
          if (types.includes("string"))
            return (
              <TextInput
                {...p}
                className={s.input}
                type={f.secret ? "password" : "text"}
                autoComplete={f.secret ? "new-password" : "off"}
                spellCheck={false}
                value={typeof value === "string" ? value : ""}
                placeholder={asked ? undefined : f.secret && secretSaved ? t("settings.secretPlaceholder") : isNullable(schema) ? t("settings.notSet") : undefined}
                disabled={disabled}
                onChange={(e) => onChange(e.target.value)}
              />
            );
          return (
            <code id={p.id} className={shared.mutedSmall}>
              {JSON.stringify(value)}
            </code>
          );
        }}
      </Field>
    );
  }

  return (
    <div id={`setting-${f.id}`} className={cx(s.setting, shared.highlight)} aria-busy={card === "loading" || undefined}>
      {control}
      <div className={s.meta}>
        {f.fromEnv ? (
          <Badge tone="info">{t("settings.setBy", { env: schema["x-env"] ?? "" })}</Badge>
        ) : (
          card ? <CodecDefault /> : <span>{t("settings.default", { value: f.secret ? t("settings.notSet") : (choices?.find((c) => c.value === def)?.label ?? formatValue(def, t)) })}</span>
        )}
        {f.restart && <span>{t("settings.appliesAfterRestart")}</span>}
        {f.rescan && <span>{t("settings.appliesAfterRefresh")}</span>}
        {schema["x-docs"] && (
          <a className={s.metaLink} href={schema["x-docs"]} target="_blank" rel="noreferrer">
            <SpokenLabel spoken={t("settings.learnMoreAbout", { title: f.title })}>{t("settings.learnMore")}</SpokenLabel>
          </a>
        )}
        {!f.fromEnv && (asked || !atDefault) && (
          <button type="button" className={s.metaButton} onClick={() => onChange(null)}>
            {asked ? (
              <SpokenLabel spoken={t("admin.settings.removeSecretField", { title: f.title })}>{t("admin.settings.removeSecret")}</SpokenLabel>
            ) : (
              <SpokenLabel spoken={t("settings.resetField", { title: f.title })}>{t("settings.reset")}</SpokenLabel>
            )}
          </button>
        )}
      </div>
    </div>
  );
}
