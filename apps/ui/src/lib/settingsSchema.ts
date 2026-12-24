import type { SettingsView } from "@truckbed/api-client";
import type { Access, SettingsArea } from "./session";

/**
 * Reading the server's settings schema (`GET /settings`, DESIGN.md §11): every registered
 * setting becomes a field on the page its `x-category` names, with no UI work per setting.
 */

export type FieldSchema = {
  title?: string;
  description?: string;
  type?: string | string[];
  default?: unknown;
  /** An enum's options; `title` is what the UI calls one (the value otherwise). */
  oneOf?: { const?: unknown; title?: string; description?: string }[];
  enum?: unknown[];
  minimum?: number;
  maximum?: number;
  "x-category"?: string;
  "x-advanced"?: boolean;
  "x-restart"?: boolean;
  "x-rescan"?: boolean;
  "x-secret"?: boolean;
  /** On a secret: the settings of its section that say where it is sent. */
  "x-secret-for"?: string[];
  "x-docs"?: string;
  "x-env"?: string;
  /** A control that picks from what the server finds: `graphics-card` lists its graphics cards. */
  "x-picker"?: string;
};
type SectionSchema = { title?: string; "x-category"?: string; "x-area"?: SettingsArea; properties?: Record<string, FieldSchema> };

export type SettingField = {
  /** `section.key`, unique. */
  id: string;
  section: string;
  sectionTitle: string;
  /** The settings area a role needs for the section. A plugin's own settings are in none. */
  area?: SettingsArea;
  key: string;
  schema: FieldSchema;
  title: string;
  category: string;
  advanced: boolean;
  restart: boolean;
  /** Titles already in the libraries pick the change up from a metadata refresh. */
  rescan: boolean;
  secret: boolean;
  /** Set by an environment variable: read-only here. */
  fromEnv: boolean;
};

/** Secrets read back as this; it means "a value is saved". */
export const MASK = "********";

/** `max_cpu_transcodes` → "Max cpu transcodes" (when a setting has no title). */
export function humanize(key: string): string {
  const text = key.replace(/[_-]+/g, " ").trim();
  return text.charAt(0).toUpperCase() + text.slice(1);
}

export const typesOf = (f: FieldSchema) => (Array.isArray(f.type) ? f.type : f.type ? [f.type] : []);
export const isNullable = (f: FieldSchema) => typesOf(f).includes("null");
export const isNumeric = (f: FieldSchema) => typesOf(f).some((t) => t === "integer" || t === "number");

/** An enum setting's options, each with its label (the schema's title, else the value). */
export function choicesOf(f: FieldSchema): { value: string; label: string; description?: string }[] | null {
  if (f.oneOf?.length && f.oneOf.every((o) => typeof o.const === "string"))
    return f.oneOf.map((o) => ({ value: o.const as string, label: o.title ?? (o.const as string), description: o.description }));
  if (f.enum?.every((v) => typeof v === "string")) return f.enum.map((value) => ({ value, label: value }));
  return null;
}

/** Every field in the schema, in schema order. */
export function settingFields(view: SettingsView): SettingField[] {
  const schema = view.schema as { properties?: Record<string, SectionSchema> };
  const out: SettingField[] = [];
  for (const [section, s] of Object.entries(schema.properties ?? {})) {
    for (const [key, f] of Object.entries(s.properties ?? {})) {
      const id = `${section}.${key}`;
      out.push({
        id,
        section,
        sectionTitle: s.title ?? humanize(section),
        area: s["x-area"],
        key,
        schema: f,
        title: f.title ?? humanize(key),
        category: f["x-category"] ?? s["x-category"] ?? section,
        advanced: f["x-advanced"] === true,
        restart: f["x-restart"] === true,
        rescan: f["x-rescan"] === true,
        secret: f["x-secret"] === true,
        fromEnv: view.envOverrides.includes(id),
      });
    }
  }
  return out;
}

/**
 * The fields the signed-in user manages. The server answers with their sections only; the area
 * each section names is checked here too, so an answer from before their role changed shows
 * nothing it doesn't give any more.
 */
export const managedFields = (view: SettingsView | undefined, can: Access): SettingField[] =>
  view ? settingFields(view).filter((f) => can(f.area ?? "any_area")) : [];

/**
 * Categories that aren't one of the Server area's own pages (`isKnown`), with a title: the
 * section that names the category, else the field's own section.
 */
export function extraCategories(view: SettingsView | undefined, can: Access, isKnown: (category: string) => boolean): { id: string; title: string }[] {
  if (!view) return [];
  const schema = view.schema as { properties?: Record<string, SectionSchema> };
  const seen = new Map<string, string>();
  for (const f of managedFields(view, can)) {
    if (isKnown(f.category) || seen.has(f.category)) continue;
    const section = Object.values(schema.properties ?? {}).find((s) => s["x-category"] === f.category);
    seen.set(f.category, section?.title ?? f.sectionTitle);
  }
  return [...seen].map(([id, title]) => ({ id, title }));
}

/** Whether every word of `query` appears in one of `texts` (case-insensitive). */
export function matches(query: string, texts: (string | undefined)[]): boolean {
  const hay = texts.filter(Boolean).join("\n").toLowerCase();
  return query
    .toLowerCase()
    .split(/\s+/)
    .filter(Boolean)
    .every((w) => hay.includes(w));
}

export const sameValue = (a: unknown, b: unknown) => JSON.stringify(a ?? null) === JSON.stringify(b ?? null);
