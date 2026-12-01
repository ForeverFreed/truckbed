import type { HardwareInfo } from "@nitrate/api-client";
import { useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { useHardware, useSaveSettings, useSettings } from "@/api/queries";
import { Badge } from "@/components/Badge";
import { Button } from "@/components/Button";
import { Field, Form, FormError, TextInput } from "@/components/Field";
import { Page, Section } from "@/components/Page";
import { Select } from "@/components/Select";
import { Delayed, SkeletonText } from "@/components/Skeleton";
import { ErrorState } from "@/components/States";
import { toast } from "@/components/Toast";
import { Switch } from "@/components/Toggle";
import { errorDetail, errorText } from "@/lib/errors";
import s from "./Admin.module.css";

/**
 * Server settings, rendered from the server's settings schema: every registered setting
 * shows up without UI work. Explicit save per section (DESIGN.md §6.5). Track D5 turns this
 * into the full settings area (§11).
 */

type FieldSchema = {
  type?: string | string[];
  description?: string;
  default?: unknown;
  oneOf?: { const?: string; description?: string }[];
  enum?: string[];
  minimum?: number;
  maximum?: number;
  "x-restart"?: boolean;
  "x-secret"?: boolean;
  "x-env"?: string;
};
type SectionSchema = { title?: string; description?: string; properties?: Record<string, FieldSchema> };
type Values = Record<string, Record<string, unknown>>;

/** Sections shown first; the rest follow alphabetically. */
const ORDER = ["transcoding", "library", "metadata", "server", "auth", "logging"];
/** Radix Select can't use "" as a value. */
const AUTO = "__auto__";

const typesOf = (f: FieldSchema) => (Array.isArray(f.type) ? f.type : f.type ? [f.type] : []);
const nullable = (f: FieldSchema) => typesOf(f).includes("null");

/** `max_transcodes` → "Max transcodes" (schema keys; the server's text isn't translated yet). */
function labelOf(key: string): string {
  const text = key.replace(/_/g, " ");
  return text.charAt(0).toUpperCase() + text.slice(1);
}

function choicesOf(f: FieldSchema): { value: string; description?: string }[] | null {
  if (f.oneOf?.every((o) => typeof o.const === "string")) return f.oneOf.map((o) => ({ value: o.const as string, description: o.description }));
  if (f.enum) return f.enum.map((value) => ({ value }));
  return null;
}

export default function AdminSettings() {
  const { t } = useTranslation();
  const settings = useSettings();
  const hardware = useHardware();

  if (settings.error && !settings.data)
    return (
      <Page title={t("nav.adminSettings")}>
        <ErrorState error={settings.error} onRetry={() => void settings.refetch()} />
      </Page>
    );
  if (!settings.data)
    return (
      <Page title={t("nav.adminSettings")}>
        <Delayed>
          <SkeletonText lines={8} />
        </Delayed>
      </Page>
    );

  const schema = settings.data.schema as { properties?: Record<string, SectionSchema> };
  const values = settings.data.values as Values;
  const sections = Object.keys(schema.properties ?? {}).sort((a, b) => {
    const ia = ORDER.indexOf(a);
    const ib = ORDER.indexOf(b);
    return (ia < 0 ? 99 : ia) - (ib < 0 ? 99 : ib) || a.localeCompare(b);
  });

  return (
    <Page title={t("nav.adminSettings")}>
      {settings.data.restartRequired && (
        <p className={s.notice} role="status">
          {t("admin.settings.restartPending")}
        </p>
      )}
      <div className={s.settingsSections}>
        {hardware.data && <HardwarePanel info={hardware.data} />}
        {sections.map((key) => (
          <SectionForm
            key={key}
            sectionKey={key}
            schema={schema.properties?.[key] ?? {}}
            values={values[key] ?? {}}
            envOverrides={settings.data.envOverrides}
            renderNodes={hardware.data?.renderNodes ?? []}
          />
        ))}
      </div>
    </Page>
  );
}

function HardwarePanel({ info }: { info: HardwareInfo }) {
  const { t } = useTranslation();
  const gpu = info.encoder !== "software";
  return (
    <section className={s.panel} aria-labelledby="hw-title">
      <h2 id="hw-title" className={s.listName}>
        {t("admin.settings.hardwareTitle")}
      </h2>
      <p>{gpu ? t("admin.settings.usingGpu", { api: info.encoder.toUpperCase(), device: info.device ?? "" }) : t("admin.settings.usingCpu")}</p>
      {info.problem && (
        <p className={s.muted}>
          <Badge tone="warning">{t("admin.settings.gpuNotUsed")}</Badge> {info.problem}
        </p>
      )}
      {info.vaapi && (
        <dl className={s.facts}>
          <dt>{t("admin.settings.driver")}</dt>
          <dd>{info.vaapi.driver}</dd>
          <dt>{t("admin.settings.decodes")}</dt>
          <dd>{info.vaapi.decode.map((c) => `${c.codec.toUpperCase()} ${c.bitDepth}-bit`).join(", ") || "—"}</dd>
          <dt>{t("admin.settings.encodes")}</dt>
          <dd>{info.vaapi.encode.map((c) => c.toUpperCase()).join(", ")}</dd>
          <dt>{t("admin.settings.toneMapping")}</dt>
          <dd>{info.vaapi.tonemap ? t("admin.settings.toneMapGpu") : t("admin.settings.toneMapCpu")}</dd>
        </dl>
      )}
      {!gpu && info.renderNodes.length === 0 && <p className={s.muted}>{t("admin.settings.noGpuHint")}</p>}
    </section>
  );
}

function SectionForm(props: {
  sectionKey: string;
  schema: SectionSchema;
  values: Record<string, unknown>;
  envOverrides: string[];
  renderNodes: string[];
}) {
  const { t } = useTranslation();
  const { sectionKey, schema, values } = props;
  const [draft, setDraft] = useState<Record<string, unknown>>({});
  const save = useSaveSettings();
  const fields = Object.entries(schema.properties ?? {});
  const changed = Object.keys(draft).length > 0;
  const title = schema.title ?? labelOf(sectionKey);

  const valueOf = (key: string) => (key in draft ? draft[key] : values[key]);
  const set = (key: string, value: unknown) =>
    setDraft((d) => {
      const next = { ...d };
      if (JSON.stringify(value) === JSON.stringify(values[key] ?? null)) delete next[key];
      else next[key] = value;
      return next;
    });

  const submit = (e: FormEvent) => {
    e.preventDefault();
    save.mutate(
      { section: sectionKey, values: draft },
      {
        onSuccess: (view) => {
          setDraft({});
          toast({ title: view.restartRequired ? t("admin.settings.savedRestart", { section: title }) : t("admin.settings.saved", { section: title }) });
        },
      },
    );
  };

  return (
    <Section title={title} id={`settings-${sectionKey}`}>
      <Form onSubmit={submit} className={s.panel}>
        {fields.map(([key, field]) => {
          const fromEnv = props.envOverrides.includes(`${sectionKey}.${key}`);
          const value = valueOf(key);
          const choices = choicesOf(field);
          const types = typesOf(field);
          const meta = (
            <span className={s.fieldMeta}>
              {field.description}
              {field["x-restart"] && <Badge>{t("admin.settings.needsRestart")}</Badge>}
              {fromEnv && <Badge tone="info">{t("admin.settings.setBy", { env: field["x-env"] ?? "" })}</Badge>}
            </span>
          );

          if (types.includes("boolean"))
            return <Switch key={key} label={labelOf(key)} description={meta} checked={value === true} disabled={fromEnv} onCheckedChange={(v) => set(key, v)} />;

          return (
            <Field key={key} label={labelOf(key)} helper={meta}>
              {(p) => {
                if (key === "vaapi_device") {
                  const nodes = [...new Set([...props.renderNodes, ...(typeof value === "string" && value ? [value] : [])])];
                  return (
                    <Select
                      id={p.id}
                      aria-describedby={p["aria-describedby"]}
                      disabled={fromEnv}
                      value={typeof value === "string" && value ? value : AUTO}
                      onValueChange={(v) => set(key, v === AUTO ? null : v)}
                      options={[{ value: AUTO, label: t("admin.settings.firstGpu") }, ...nodes.map((n) => ({ value: n, label: n }))]}
                    />
                  );
                }
                if (choices)
                  return (
                    <Select
                      id={p.id}
                      aria-describedby={p["aria-describedby"]}
                      disabled={fromEnv}
                      value={String(value ?? "")}
                      onValueChange={(v) => set(key, v)}
                      options={choices.map((c) => ({ value: c.value, label: c.value, description: c.description }))}
                    />
                  );
                if (types.includes("integer") || types.includes("number"))
                  return (
                    <TextInput
                      {...p}
                      type="number"
                      inputMode="numeric"
                      min={field.minimum}
                      max={field.maximum}
                      step={types.includes("integer") ? 1 : "any"}
                      value={value === null || value === undefined ? "" : String(value)}
                      placeholder={nullable(field) ? t("admin.settings.notSet") : undefined}
                      disabled={fromEnv}
                      onChange={(e) => {
                        const raw = e.target.value;
                        if (raw === "") set(key, nullable(field) ? null : (field.default ?? 0));
                        else set(key, Number(raw));
                      }}
                    />
                  );
                if (types.includes("string"))
                  return (
                    <TextInput
                      {...p}
                      type={field["x-secret"] ? "password" : "text"}
                      autoComplete="off"
                      value={typeof value === "string" ? value : ""}
                      placeholder={nullable(field) ? t("admin.settings.notSet") : undefined}
                      disabled={fromEnv}
                      onChange={(e) => set(key, e.target.value === "" && nullable(field) ? null : e.target.value)}
                    />
                  );
                return <code>{JSON.stringify(value)}</code>;
              }}
            </Field>
          );
        })}
        {save.error && (
          <FormError>
            {errorText(save.error)} {errorDetail(save.error)}
          </FormError>
        )}
        <div className={s.formActions}>
          {changed && (
            <Button variant="ghost" onClick={() => setDraft({})}>
              {t("admin.settings.discard")}
            </Button>
          )}
          <Button type="submit" variant="secondary" disabled={!changed} loading={save.isPending}>
            {t("common.save")}
          </Button>
        </div>
      </Form>
    </Section>
  );
}
