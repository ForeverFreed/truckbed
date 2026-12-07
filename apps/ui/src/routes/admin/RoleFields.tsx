import type { Library } from "@truckbed/api-client";
import { useTranslation } from "react-i18next";
import type { LibraryAccess, Role } from "@/api/roles";
import { Field } from "@/components/Field";
import { Select } from "@/components/Select";
import { Checkbox, RadioGroup } from "@/components/Toggle";
import type { Permission } from "@/lib/session";
import shared from "@/styles/shared.module.css";
import s from "./Admin.module.css";
import "@/i18n/admin";

/**
 * The role and library fields the user and invite forms share (DESIGN.md §11): a role picker,
 * and where the account's libraries come from (the role's, the role's plus a list of its own,
 * or only that list) with a line saying what that adds up to.
 */

/** A role whose accounts always see every library: Admin, and any that manages libraries. */
export const hasFullAccess = (role: Role) => role.builtin === "admin" || role.permissions.includes("manage_libraries");

/** Whether someone with these permissions may give out or change this role: it holds nothing they lack. */
export const withinReach = (permissions: Permission[], can: (permission: Permission) => boolean) => permissions.every(can);

/** Tick or untick one library in a list of ids. */
const toggleLibrary = (ids: number[], id: number, on: boolean) => (on ? [...ids.filter((x) => x !== id), id] : ids.filter((x) => x !== id));

/** A checkbox per library (or a line saying there are none yet). */
export function LibraryChecklist({ libraries, ids, onChange }: { libraries: Library[]; ids: number[]; onChange: (ids: number[]) => void }) {
  const { t } = useTranslation();
  return (
    <div className={s.checklist}>
      {libraries.length === 0 && <p className={shared.mutedSmall}>{t("admin.users.noLibraries")}</p>}
      {libraries.map((lib) => (
        <Checkbox key={lib.id} label={lib.name} checked={ids.includes(lib.id)} onCheckedChange={(on) => onChange(toggleLibrary(ids, lib.id, on))} />
      ))}
    </div>
  );
}

/**
 * The role picker. Roles that hold a permission the signed-in user lacks are listed but can't
 * be picked; `locked` says why the role can't change at all (your own, outside the Admin role).
 */
export function RoleField({
  roles,
  value,
  onChange,
  can,
  locked,
}: {
  roles: Role[] | undefined;
  value: number | undefined;
  onChange: (roleId: number) => void;
  can: (permission: Permission) => boolean;
  locked?: string;
}) {
  const { t } = useTranslation();
  return (
    <Field label={t("admin.users.role")} helper={locked}>
      {(p) => (
        <Select
          {...p}
          value={value === undefined ? "" : String(value)}
          onValueChange={(v) => onChange(Number(v))}
          disabled={!roles || Boolean(locked)}
          options={(roles ?? []).map((r) => {
            const reachable = withinReach(r.permissions, can);
            return { value: String(r.id), label: r.name, disabled: !reachable, description: reachable ? undefined : t("admin.access.cantAssign") };
          })}
        />
      )}
    </Field>
  );
}

/** The libraries an account ends up with: `"all"`, or the ones of `libraries` it sees. */
function seen(role: Role | undefined, mode: LibraryAccess, own: number[], libraries: Library[]): "all" | Library[] {
  if (!role) return [];
  if (hasFullAccess(role) || (mode !== "own" && role.allLibraries)) return "all";
  const ids = mode === "role" ? role.libraryIds : mode === "own" ? own : [...role.libraryIds, ...own];
  return libraries.filter((l) => ids.includes(l.id));
}

/**
 * Where an account's (or an invite's accounts') libraries come from. A role with full library
 * access takes no list: the other two choices are off and the line below says why.
 */
export function LibraryAccessFields({
  role,
  libraries,
  mode,
  onModeChange,
  ids,
  onIdsChange,
}: {
  role: Role | undefined;
  libraries: Library[];
  mode: LibraryAccess;
  onModeChange: (mode: LibraryAccess) => void;
  /** The account's own list; kept while the mode doesn't use it. */
  ids: number[];
  onIdsChange: (ids: number[]) => void;
}) {
  const { t } = useTranslation();
  const full = role ? hasFullAccess(role) : false;
  const shown = full ? "role" : mode;
  const result = seen(role, shown, ids, libraries);
  return (
    <>
      <RadioGroup<LibraryAccess>
        label={t("admin.users.access")}
        value={shown}
        onValueChange={onModeChange}
        options={[
          { value: "role", label: t("admin.access.role") },
          { value: "role_plus", label: t("admin.access.rolePlus"), disabled: full },
          { value: "own", label: t("admin.access.own"), disabled: full },
        ]}
      />
      {shown !== "role" && <LibraryChecklist libraries={libraries} ids={ids} onChange={onIdsChange} />}
      <p className={shared.mutedSmall} aria-live="polite" data-access-summary="">
        {!role
          ? ""
          : full
            ? t("admin.access.locked")
            : result === "all"
              ? t("admin.access.seesAll")
              : result.length === 0
                ? t("admin.access.seesNone")
                : t("admin.access.seesSome", { libraries: result.map((l) => l.name).join(", ") })}
      </p>
    </>
  );
}
