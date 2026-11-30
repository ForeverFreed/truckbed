import type { HardwareInfo, SettingsView } from "@nitrate/api-client";
import { useState, type FormEvent } from "react";
import { ErrorState, InlineError, Loading } from "../../components/States";
import { api, call, errorMessage, useApi } from "../../lib/api";

/**
 * Settings, rendered from the server's settings schema: every registered setting shows up
 * here without UI work. Phase 5 replaces this with the full dashboard.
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

function types(f: FieldSchema): string[] {
  return Array.isArray(f.type) ? f.type : f.type ? [f.type] : [];
}

function nullable(f: FieldSchema) {
  return types(f).includes("null");
}

/** `max_transcodes` → "Max transcodes". */
function labelOf(key: string): string {
  const text = key.replace(/_/g, " ");
  return text.charAt(0).toUpperCase() + text.slice(1);
}

function choicesOf(f: FieldSchema): { value: string; help?: string }[] | null {
  if (f.oneOf?.every((o) => typeof o.const === "string"))
    return f.oneOf.map((o) => ({ value: o.const as string, help: o.description }));
  if (f.enum) return f.enum.map((value) => ({ value }));
  return null;
}

export function AdminSettings() {
  const settings = useApi((signal) => call(api.GET("/api/v1/settings", { signal })), []);
  const hardware = useApi((signal) => call(api.GET("/api/v1/system/transcoding", { signal })), []);
  const [view, setView] = useState<SettingsView | null>(null);
  const current = view ?? settings.data ?? null;

  if (settings.error && !current) return <ErrorState message={settings.error} onRetry={settings.reload} />;
  if (!current) return <Loading />;

  const schema = current.schema as { properties?: Record<string, SectionSchema> };
  const values = current.values as Values;
  const sections = Object.keys(schema.properties ?? {}).sort((a, b) => {
    const ia = ORDER.indexOf(a);
    const ib = ORDER.indexOf(b);
    return (ia < 0 ? 99 : ia) - (ib < 0 ? 99 : ib) || a.localeCompare(b);
  });

  return (
    <section aria-labelledby="settings-title">
      <div className="section-head">
        <h2 id="settings-title">Settings</h2>
      </div>
      {current.restartRequired && (
        <p className="notice" role="status">
          Saved. Some changes apply after the server restarts.
        </p>
      )}
      {hardware.data && <HardwarePanel info={hardware.data} />}
      {sections.map((key) => (
        <SectionForm
          key={key}
          sectionKey={key}
          schema={schema.properties?.[key] ?? {}}
          values={values[key] ?? {}}
          envOverrides={current.envOverrides}
          renderNodes={hardware.data?.renderNodes ?? []}
          onSaved={setView}
        />
      ))}
    </section>
  );
}

function HardwarePanel({ info }: { info: HardwareInfo }) {
  const gpu = info.encoder !== "software";
  return (
    <div className="panel" aria-labelledby="hw-title">
      <h3 id="hw-title">Transcoding hardware</h3>
      <p>
        {gpu ? (
          <>
            Converting video on the <strong>GPU</strong> ({info.encoder.toUpperCase()}, <code>{info.device}</code>).
          </>
        ) : (
          <>
            Converting video on the <strong>CPU</strong>.
          </>
        )}
      </p>
      {info.problem && <p className="form-error">GPU not used: {info.problem}</p>}
      {info.vaapi && (
        <dl className="hw-caps">
          <dt>Driver</dt>
          <dd>{info.vaapi.driver}</dd>
          <dt>Decodes</dt>
          <dd>{info.vaapi.decode.map((c) => `${c.codec.toUpperCase()} ${c.bitDepth}-bit`).join(", ") || "nothing"}</dd>
          <dt>Encodes</dt>
          <dd>{info.vaapi.encode.map((c) => c.toUpperCase()).join(", ")}</dd>
          <dt>HDR tone-mapping</dt>
          <dd>{info.vaapi.tonemap ? "on the GPU" : "on the CPU (after GPU scaling)"}</dd>
        </dl>
      )}
      {!gpu && info.renderNodes.length === 0 && (
        <p className="muted small">
          No GPU is visible to the server. In Docker, pass it in with <code>--device /dev/dri</code>.
        </p>
      )}
    </div>
  );
}

function SectionForm(props: {
  sectionKey: string;
  schema: SectionSchema;
  values: Record<string, unknown>;
  envOverrides: string[];
  renderNodes: string[];
  onSaved: (view: SettingsView) => void;
}) {
  const { sectionKey, schema, values } = props;
  const [draft, setDraft] = useState<Record<string, unknown>>({});
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const fields = Object.entries(schema.properties ?? {});
  const changed = Object.keys(draft).length > 0;

  const valueOf = (key: string) => (key in draft ? draft[key] : values[key]);
  const set = (key: string, value: unknown) =>
    setDraft((d) => {
      const nextDraft = { ...d };
      if (JSON.stringify(value) === JSON.stringify(values[key] ?? null)) delete nextDraft[key];
      else nextDraft[key] = value;
      return nextDraft;
    });

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    setSaving(true);
    setError(null);
    try {
      const view = await call(
        api.PUT("/api/v1/settings/{section}", { params: { path: { section: sectionKey } }, body: draft }),
      );
      setDraft({});
      props.onSaved(view);
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setSaving(false);
    }
  };

  return (
    <form className="panel form settings-section" onSubmit={submit} aria-labelledby={`settings-${sectionKey}`}>
      <h3 id={`settings-${sectionKey}`}>{schema.title ?? labelOf(sectionKey)}</h3>
      {fields.map(([key, field]) => {
        const id = `setting-${sectionKey}-${key}`;
        const fromEnv = props.envOverrides.includes(`${sectionKey}.${key}`);
        const value = valueOf(key);
        const choices = choicesOf(field);
        const t = types(field);
        const help = (
          <small className="muted">
            {field.description}
            {field["x-restart"] && <span className="pill">Needs restart</span>}
            {fromEnv && <span className="pill pill-accent">Set by {field["x-env"]}</span>}
          </small>
        );

        if (t.includes("boolean"))
          return (
            <div key={key} className="field">
              <label className="radio" htmlFor={id}>
                <input id={id} type="checkbox" checked={value === true} disabled={fromEnv} onChange={(e) => set(key, e.target.checked)} />
                <span>{labelOf(key)}</span>
              </label>
              {help}
            </div>
          );

        let input;
        if (key === "vaapi_device") {
          const options = [...new Set([...props.renderNodes, ...(typeof value === "string" && value ? [value] : [])])];
          input = (
            <select id={id} value={typeof value === "string" ? value : ""} disabled={fromEnv} onChange={(e) => set(key, e.target.value || null)}>
              <option value="">Automatic (first GPU)</option>
              {options.map((n) => (
                <option key={n} value={n}>
                  {n}
                </option>
              ))}
            </select>
          );
        } else if (choices) {
          input = (
            <select id={id} value={String(value ?? "")} disabled={fromEnv} onChange={(e) => set(key, e.target.value)}>
              {choices.map((c) => (
                <option key={c.value} value={c.value}>
                  {c.value}
                  {c.help ? ` – ${c.help}` : ""}
                </option>
              ))}
            </select>
          );
        } else if (t.includes("integer") || t.includes("number")) {
          input = (
            <input
              id={id}
              type="number"
              inputMode="numeric"
              min={field.minimum}
              max={field.maximum}
              step={t.includes("integer") ? 1 : "any"}
              value={value === null || value === undefined ? "" : String(value)}
              placeholder={nullable(field) ? "Not set" : undefined}
              disabled={fromEnv}
              onChange={(e) => {
                const raw = e.target.value;
                if (raw === "") set(key, nullable(field) ? null : (field.default ?? 0));
                else set(key, Number(raw));
              }}
            />
          );
        } else if (t.includes("string")) {
          input = (
            <input
              id={id}
              type={field["x-secret"] ? "password" : "text"}
              autoComplete="off"
              value={typeof value === "string" ? value : ""}
              placeholder={nullable(field) ? "Not set" : undefined}
              disabled={fromEnv}
              onChange={(e) => set(key, e.target.value === "" && nullable(field) ? null : e.target.value)}
            />
          );
        } else {
          input = <code>{JSON.stringify(value)}</code>;
        }
        return (
          <div key={key} className="field">
            <label htmlFor={id}>
              <span>{labelOf(key)}</span>
            </label>
            {input}
            {help}
          </div>
        );
      })}
      {error && <InlineError message={error} />}
      <div className="actions">
        <button type="submit" className="btn btn-primary" disabled={!changed || saving}>
          {saving ? "Saving…" : "Save"}
        </button>
        {changed && (
          <button type="button" className="btn btn-ghost" onClick={() => setDraft({})}>
            Undo changes
          </button>
        )}
      </div>
    </form>
  );
}