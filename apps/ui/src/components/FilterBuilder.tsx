import type { FilterField, FilterGroup, FilterOp, FilterRule, LibraryFilterOptions } from "@truckbed/api-client";
import { Plus, Trash2, X } from "lucide-react";
import { useState } from "react";
import { useTranslation } from "react-i18next";
import { codecName, resolutionName } from "@/lib/format";
import { isDetailField, RESOLUTIONS } from "@/lib/libraryView";
import { useFileDetails } from "@/lib/session";
import { useDraft } from "@/lib/useDraft";
import { Button, IconButton } from "./Button";
import { TextInput } from "./Field";
import s from "./FilterBuilder.module.css";
import { Select } from "./Select";

/**
 * "More filters" (DESIGN.md §10): rules on any field, matched all together or any one, with
 * one level of nested groups (e.g. "4K, and either Drama or before 1980"). Changes apply as
 * you make them; a rule without a value yet doesn't filter. The rules live in the URL (§5.2)
 * and can be saved as a smart view. A lazy chunk, loaded when opened.
 */

type Kind = "text" | "number" | "choice" | "bool";
type FieldSpec = { field: FilterField; ops: FilterOp[]; kind: Kind; unit?: "minutes" | "gb" | "days" };

const FIELDS: FieldSpec[] = [
  { field: "title", ops: ["contains", "notContains"], kind: "text" },
  { field: "genre", ops: ["is", "isNot"], kind: "choice" },
  { field: "year", ops: ["is", "isNot", "gt", "lt"], kind: "number" },
  { field: "rating", ops: ["gt", "lt"], kind: "number" },
  { field: "runtime", ops: ["gt", "lt"], kind: "number", unit: "minutes" },
  { field: "resolution", ops: ["is", "isNot"], kind: "choice" },
  { field: "codec", ops: ["is", "isNot"], kind: "choice" },
  { field: "hdr", ops: ["is"], kind: "bool" },
  { field: "added", ops: ["lt", "gt"], kind: "number", unit: "days" },
  { field: "size", ops: ["gt", "lt"], kind: "number", unit: "gb" },
  { field: "played", ops: ["is"], kind: "bool" },
  { field: "missingMetadata", ops: ["is"], kind: "bool" },
];

const spec = (f: FilterField) => FIELDS.find((x) => x.field === f) ?? FIELDS[0]!;
const GB = 1_000_000_000;

export default function FilterBuilder({
  value,
  onChange,
  options,
  onClose,
}: {
  value: FilterGroup | null;
  onChange: (next: FilterGroup | null) => void;
  /** What occurs in the library (genres, codecs, resolutions). */
  options: LibraryFilterOptions | undefined;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const [latest, send] = useSent(value, onChange);
  const group: FilterGroup = latest ?? { match: "all", rules: [], groups: [] };
  const choices = (f: FilterField): { value: string; label: string }[] => {
    if (f === "genre") return (options?.genres ?? []).map((g) => ({ value: g, label: g }));
    if (f === "codec") return (options?.videoCodecs ?? []).map((c) => ({ value: c, label: codecName(c) }));
    return RESOLUTIONS.map((r) => ({ value: r, label: resolutionName(r) }));
  };
  const fileDetails = useFileDetails();
  // Fields with nothing to choose from (no genres yet) aren't offered, nor are file details
  // to a role that doesn't see them.
  const fields = FIELDS.filter((f) => (fileDetails || !isDetailField(f.field)) && (f.kind !== "choice" || choices(f.field).length > 0));
  const newRule = (field: FilterField = fields[0]?.field ?? "title"): FilterRule => {
    const sp = spec(field);
    const value = sp.kind === "bool" ? true : sp.kind === "choice" ? (choices(field)[0]?.value ?? "") : "";
    return { field, op: sp.ops[0]!, value };
  };
  const empty = (g: FilterGroup) => !(g.rules ?? []).length && !(g.groups ?? []).length;
  const set = (g: FilterGroup) => send(empty(g) ? null : g);

  return (
    <section className={s.panel} aria-labelledby="more-filters-title">
      <div className={s.head}>
        <h2 id="more-filters-title" className={s.title}>
          {t("filters.title")}
        </h2>
        <IconButton icon={X} label={t("filters.close")} onClick={onClose} size="sm" />
      </div>
      <GroupEditor
        group={group}
        onChange={set}
        fields={fields}
        choices={choices}
        newRule={newRule}
        top
        onRemove={() => send(null)}
      />
    </section>
  );
}

/**
 * The rules as last sent, which is what the editors show and build the next edit from. `value`
 * comes from the address, which lags behind fast edits: an edit built from it would undo the one
 * just before it. What comes back from those edits is ignored; anything else the address shows
 * (Back, Clear, a saved view) replaces what was sent.
 */
function useSent(value: FilterGroup | null, onChange: (next: FilterGroup | null) => void): [FilterGroup | null, (next: FilterGroup | null) => void] {
  const now = JSON.stringify(value);
  const [seen, setSeen] = useState(now);
  const [latest, setLatest] = useState(value);
  const [pending, setPending] = useState<string[]>([]);
  if (now !== seen) {
    setSeen(now);
    const i = pending.indexOf(now);
    if (i >= 0) setPending(pending.slice(i + 1));
    else {
      setLatest(value);
      setPending([]);
    }
  }
  const send = (next: FilterGroup | null) => {
    const key = JSON.stringify(next);
    setLatest(next);
    // Sent twice in a row, it comes back once.
    setPending((p) => (key === (p.length ? p[p.length - 1] : seen) ? p : [...p, key]));
    onChange(next);
  };
  return [latest, send];
}

function GroupEditor({
  group,
  onChange,
  fields,
  choices,
  newRule,
  top,
  onRemove,
}: {
  group: FilterGroup;
  onChange: (g: FilterGroup) => void;
  fields: FieldSpec[];
  choices: (f: FilterField) => { value: string; label: string }[];
  newRule: (field?: FilterField) => FilterRule;
  top?: boolean;
  onRemove: () => void;
}) {
  const { t } = useTranslation();
  const rules = group.rules ?? [];
  const groups = group.groups ?? [];
  const setRule = (i: number, r: FilterRule) => onChange({ ...group, rules: rules.map((x, j) => (j === i ? r : x)) });
  return (
    <div className={top ? s.group : s.nested} role="group" aria-label={top ? t("filters.title") : t("filters.group")}>
      <div className={s.matchRow}>
        <span className={s.matchLabel}>{top ? t("filters.matchTop") : t("filters.matchGroup")}</span>
        <div className={s.matchSelect}>
          <Select
            aria-label={t("filters.match")}
            value={group.match}
            onValueChange={(m) => onChange({ ...group, match: m === "any" ? "any" : "all" })}
            options={[
              { value: "all", label: t("filters.all") },
              { value: "any", label: t("filters.any") },
            ]}
          />
        </div>
        {!top && <IconButton icon={Trash2} label={t("filters.removeGroup")} onClick={onRemove} size="sm" />}
      </div>
      {rules.length === 0 && groups.length === 0 && <p className={s.empty}>{t("filters.empty")}</p>}
      <ol className={s.rules}>
        {rules.map((r, i) => (
          <li key={i}>
            <RuleEditor
              rule={r}
              n={i + 1}
              fields={fields}
              choices={choices}
              newRule={newRule}
              onChange={(next) => setRule(i, next)}
              onRemove={() => onChange({ ...group, rules: rules.filter((_, j) => j !== i) })}
            />
          </li>
        ))}
      </ol>
      {groups.map((g, i) => (
        <GroupEditor
          key={i}
          group={g}
          fields={fields}
          choices={choices}
          newRule={newRule}
          onChange={(next) => onChange({ ...group, groups: groups.map((x, j) => (j === i ? next : x)) })}
          onRemove={() => onChange({ ...group, groups: groups.filter((_, j) => j !== i) })}
        />
      ))}
      <div className={s.actions}>
        <Button size="sm" variant="secondary" icon={Plus} onClick={() => onChange({ ...group, rules: [...rules, newRule()] })}>
          {t("filters.addRule")}
        </Button>
        {top && (
          <Button
            size="sm"
            variant="ghost"
            icon={Plus}
            onClick={() => onChange({ ...group, groups: [...groups, { match: group.match === "all" ? "any" : "all", rules: [newRule()], groups: [] }] })}
          >
            {t("filters.addGroup")}
          </Button>
        )}
        {top && (rules.length > 0 || groups.length > 0) && (
          <Button size="sm" variant="ghost" onClick={onRemove}>
            {t("filters.clear")}
          </Button>
        )}
      </div>
    </div>
  );
}

function RuleEditor({
  rule,
  n,
  fields,
  choices,
  newRule,
  onChange,
  onRemove,
}: {
  rule: FilterRule;
  n: number;
  fields: FieldSpec[];
  choices: (f: FilterField) => { value: string; label: string }[];
  newRule: (field?: FilterField) => FilterRule;
  onChange: (r: FilterRule) => void;
  onRemove: () => void;
}) {
  const { t } = useTranslation();
  const sp = spec(rule.field);
  const fieldLabel = (f: FilterField) => t(`filters.field.${f}`);
  const opLabel = (op: FilterOp) => {
    if (op === "gt" || op === "lt") return t(`filters.op.${rule.field}.${op}` as "filters.op.year.gt");
    return t(`filters.op.${op}`);
  };
  const unit = sp.unit === "days" ? (rule.op === "gt" ? t("filters.unit.daysAgo") : t("filters.unit.days")) : sp.unit ? t(`filters.unit.${sp.unit}`) : null;

  return (
    <div className={s.rule} role="group" aria-label={t("filters.rule", { n })}>
      <div className={s.fieldSelect}>
        <Select aria-label={t("filters.fieldLabel")} value={rule.field} onValueChange={(f) => onChange(newRule(f as FilterField))} options={fields.map((f) => ({ value: f.field, label: fieldLabel(f.field) }))} />
      </div>
      {sp.ops.length > 1 && (
        <div className={s.opSelect}>
          <Select aria-label={t("filters.condition")} value={rule.op} onValueChange={(op) => onChange({ ...rule, op: op as FilterOp })} options={sp.ops.map((op) => ({ value: op, label: opLabel(op) }))} />
        </div>
      )}
      <div className={s.value}>
        {sp.kind === "bool" ? (
          <Select
            aria-label={t("filters.value")}
            value={rule.value === false ? "no" : "yes"}
            onValueChange={(v) => onChange({ ...rule, value: v === "yes" })}
            options={[
              { value: "yes", label: t("filters.yes") },
              { value: "no", label: t("filters.no") },
            ]}
          />
        ) : sp.kind === "choice" ? (
          <Select aria-label={t("filters.value")} value={typeof rule.value === "string" ? rule.value : ""} onValueChange={(v) => onChange({ ...rule, value: v })} options={choices(rule.field)} />
        ) : sp.kind === "text" ? (
          <TextValue value={typeof rule.value === "string" ? rule.value : ""} onChange={(v) => onChange({ ...rule, value: v })} />
        ) : (
          <NumberInput
            key={rule.field}
            value={typeof rule.value === "number" ? (sp.unit === "gb" ? Math.round((rule.value / GB) * 100) / 100 : rule.value) : null}
            decimals={rule.field === "rating" || sp.unit === "gb"}
            max={rule.field === "rating" ? 10 : undefined}
            onChange={(n) => onChange({ ...rule, value: n === null ? "" : sp.unit === "gb" ? Math.round(n * GB) : n })}
          />
        )}
        {unit && <span className={s.unit}>{unit}</span>}
      </div>
      <IconButton icon={X} label={t("filters.removeRule", { n })} onClick={onRemove} size="sm" />
    </div>
  );
}

/** A text value. The rules live in the URL, which lags behind fast typing: keep a draft. */
function TextValue({ value, onChange }: { value: string; onChange: (v: string) => void }) {
  const { t } = useTranslation();
  const [text, setText] = useDraft(value, onChange);
  return <TextInput aria-label={t("filters.value")} maxLength={200} value={text} onChange={(e) => setText(e.target.value)} />;
}

/**
 * A number field that keeps what you type ("2.0" on the way to "2.05") and reports the number, or
 * `null` while it's empty or not a number yet. Left alone, it shows the number that applies.
 */
function NumberInput({ value, decimals, max = Infinity, onChange }: { value: number | null; decimals: boolean; max?: number; onChange: (n: number | null) => void }) {
  const { t } = useTranslation();
  /** The number a text stands for, as it comes back from the URL. */
  const applied = (v: string) => {
    const n = Number(v);
    if (v.trim() === "" || !Number.isFinite(n) || n < 0) return "";
    return String(Math.min(max, decimals ? Math.round(n * 100) / 100 : Math.round(n)));
  };
  const [draft, setDraft] = useDraft(value === null ? "" : String(value), (v) => onChange(v === "" ? null : Number(v)));
  const [text, setText] = useState(draft);
  return (
    <TextInput
      aria-label={t("filters.value")}
      type="number"
      inputMode={decimals ? "decimal" : "numeric"}
      min={0}
      max={Number.isFinite(max) ? max : undefined}
      step={decimals ? "0.1" : "1"}
      value={applied(text) === draft ? text : draft}
      onChange={(e) => {
        setText(e.target.value);
        const next = applied(e.target.value);
        if (next !== draft) setDraft(next);
      }}
      onBlur={() => setText(draft)}
    />
  );
}
