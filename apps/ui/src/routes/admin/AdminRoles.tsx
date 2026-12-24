import type { LanguageDefaults, Library } from "@truckbed/api-client";
import type { TFunction } from "i18next";
import { Plus, ShieldCheck } from "lucide-react";
import { useId, useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { isApiError } from "@/api/client";
import { useLibraries } from "@/api/queries";
import { useCreateRole, useDeleteRole, useRoles, useUpdateRole, type Role } from "@/api/roles";
import { useThemes } from "@/api/themes";
import { Badge } from "@/components/Badge";
import { Button } from "@/components/Button";
import { ConfirmDialog, Dialog } from "@/components/Dialog";
import { Facts } from "@/components/Facts";
import { Field, Form, FormError, TextInput } from "@/components/Field";
import { Icon } from "@/components/Icon";
import { LanguageDefaultsFields, NO_LANGUAGES } from "@/components/LanguageDefaultsFields";
import { Notice } from "@/components/Notice";
import { Page } from "@/components/Page";
import { Delayed, SkeletonText } from "@/components/Skeleton";
import { SpokenLabel } from "@/components/SpokenLabel";
import { ErrorState } from "@/components/States";
import { themeName } from "@/components/ThemePicker";
import { toast } from "@/components/Toast";
import { Checkbox, RadioGroup, Switch } from "@/components/Toggle";
import { errorText } from "@/lib/errors";
import { joinMeta } from "@/lib/format";
import { PERMISSIONS, SETTINGS_AREAS, useAccess, useReach, type Permission, type SettingsArea } from "@/lib/session";
import { settle } from "@/lib/settle";
import shared from "@/styles/shared.module.css";
import { AreaChecklist, EveryArea } from "./AreaChecklist";
import { LibraryChecklist } from "./RoleFields";
import s from "./Admin.module.css";
import "@/i18n/admin";
import "@/i18n/themes";
import "@/i18n/languages";

/**
 * Server → Roles (DESIGN.md §11): what each kind of account sees and manages. A role holds its
 * accounts' libraries, whether they see file details, whether they have playlists, how many
 * streams from outside the local network each may run, which themes they may pick, their
 * default audio and subtitle languages, up to three permissions, and the settings areas its
 * accounts may see and change. The built-in Admin role only takes a new name; the default role
 * (what new sign-ups get) can't be deleted, and neither can a role that still has users. Nobody
 * changes a role that holds a permission or an area their own role lacks, or gives one out.
 */

const MAX_NAME = 64;
/** The most remote streams a role can allow per account, as the server takes it. */
const MAX_REMOTE_STREAMS = 100;

/** What a role can manage, in the order its line in the list names it. */
const MANAGES = ["manage_users", "manage_libraries", "settings", "manage_plugins"] as const satisfies readonly (Permission | "settings")[];
/** Each of them as a word in a list: "users", "libraries". */
const SHORT = {
  manage_users: "admin.roles.short.manage_users",
  manage_libraries: "admin.roles.short.manage_libraries",
  settings: "admin.roles.short.settings",
  manage_plugins: "admin.roles.short.manage_plugins",
} as const satisfies Record<Permission | "settings", string>;
const LABEL = {
  manage_users: "admin.roles.perm.manage_users",
  manage_libraries: "admin.roles.perm.manage_libraries",
  manage_plugins: "admin.roles.perm.manage_plugins",
} as const satisfies Record<Permission, string>;
const HELP = {
  manage_users: "admin.roles.permHelp.manage_users",
  manage_libraries: "admin.roles.permHelp.manage_libraries",
  manage_plugins: "admin.roles.permHelp.manage_plugins",
} as const satisfies Record<Permission, string>;

/** "All libraries", up to three names, or a count. */
function librariesText(t: TFunction, role: Role, libraries: Library[]): string {
  if (role.allLibraries) return t("admin.users.allLibraries");
  if (role.libraryIds.length === 0) return t("admin.roles.noLibraries");
  const names = libraries.filter((l) => role.libraryIds.includes(l.id)).map((l) => l.name);
  // Names only when every library of the role is one the signed-in user can name.
  return names.length === role.libraryIds.length && names.length <= 3 ? names.join(", ") : t("admin.users.libraryCount", { count: role.libraryIds.length });
}

/** What the role manages: its permissions, with the settings among them, all of them or how many areas. */
function managesText(t: TFunction, role: Role): string[] {
  const areas = role.settingsAreas.length;
  const all = areas === SETTINGS_AREAS.length;
  const held = MANAGES.filter((m) => (m === "settings" ? all : role.permissions.includes(m)));
  const some = areas > 0 && !all;
  return [
    ...(held.length > 0 ? [t("admin.roles.manages", { list: held.map((m) => t(SHORT[m])).join(", ") })] : some ? [] : [t("admin.roles.managesNothing")]),
    ...(some ? [t("admin.roles.someSettings", { count: areas, total: SETTINGS_AREAS.length })] : []),
  ];
}

export default function AdminRoles() {
  const { t } = useTranslation();
  const inReach = useReach();
  const roles = useRoles();
  const libraries = useLibraries().data ?? [];
  const remove = useDeleteRole();
  const [creating, setCreating] = useState(false);
  const [editing, setEditing] = useState<Role | null>(null);
  const [deleting, setDeleting] = useState<Role | null>(null);
  const hintId = useId();

  return (
    <Page
      title={t("server.roles")}
      actions={
        <span id="setting-add-role">
          <Button icon={Plus} onClick={() => setCreating(true)}>
            {t("admin.roles.add")}
          </Button>
        </span>
      }
    >
      <p className={shared.mutedSmall}>{t("admin.roles.intro")}</p>
      {roles.error && !roles.data ? (
        <ErrorState error={roles.error} onRetry={() => void roles.refetch()} />
      ) : !roles.data ? (
        <Delayed>
          <SkeletonText lines={4} />
        </Delayed>
      ) : (
        <ul className={s.list}>
          {roles.data.map((role) => {
            const reachable = inReach(role);
            const cantDelete = role.builtin
              ? t("admin.roles.cantDeleteBuiltIn")
              : role.userCount > 0
                ? t("admin.roles.cantDeleteInUse", { count: role.userCount })
                : null;
            // One line says why a button is off.
            const hint = !reachable ? t("admin.roles.beyondYou") : cantDelete;
            return (
              <li key={role.id} className={s.listItem}>
                <Icon icon={ShieldCheck} size="lg" className={s.listIcon} />
                <div className={s.listMain}>
                  <div className={s.listTitle}>
                    <h2 className={s.listName}>{role.name}</h2>
                    {role.builtin === "admin" && <Badge>{t("admin.roles.builtIn")}</Badge>}
                    {role.builtin === "default" && <Badge>{t("admin.roles.defaultRole")}</Badge>}
                  </div>
                  <p className={shared.mutedSmall}>
                    {joinMeta([
                      librariesText(t, role, libraries),
                      role.fileDetails ? t("admin.roles.detailsShown") : t("admin.roles.detailsHidden"),
                      !role.playlists && t("admin.roles.playlistsOff"),
                      role.remoteStreams > 0 && t("admin.roles.remoteStreamsCount", { count: role.remoteStreams }),
                      ...managesText(t, role),
                      t("admin.roles.userCount", { count: role.userCount }),
                    ])}
                  </p>
                  {hint && (
                    <p id={`${hintId}-${role.id}`} className={shared.mutedSmall}>
                      {hint}
                    </p>
                  )}
                </div>
                <div className={s.listActions}>
                  <Button size="sm" disabled={!reachable} aria-describedby={reachable ? undefined : `${hintId}-${role.id}`} onClick={() => setEditing(role)}>
                    <SpokenLabel spoken={t("admin.roles.editNamed", { name: role.name })}>{t("admin.roles.edit")}</SpokenLabel>
                  </Button>
                  <Button
                    size="sm"
                    variant="danger"
                    disabled={!reachable || cantDelete !== null}
                    aria-describedby={hint ? `${hintId}-${role.id}` : undefined}
                    onClick={() => setDeleting(role)}
                  >
                    <SpokenLabel spoken={t("admin.roles.deleteNamed", { name: role.name })}>{t("admin.roles.delete")}</SpokenLabel>
                  </Button>
                </div>
              </li>
            );
          })}
        </ul>
      )}
      {creating && <RoleDialog libraries={libraries} onClose={() => setCreating(false)} />}
      {editing && <RoleDialog key={editing.id} role={editing} libraries={libraries} onClose={() => setEditing(null)} />}
      <ConfirmDialog
        open={deleting !== null}
        onOpenChange={(o) => {
          if (!o) {
            setDeleting(null);
            remove.reset();
          }
        }}
        title={t("admin.roles.deleteTitle", { name: deleting?.name ?? "" })}
        consequence={t("admin.roles.deleteConsequence")}
        confirmLabel={t("admin.roles.delete")}
        busy={remove.isPending}
        error={remove.error ? <FormError>{isApiError(remove.error, 409) ? t("admin.roles.inUse") : errorText(remove.error)}</FormError> : null}
        onConfirm={() =>
          deleting &&
          settle(remove.mutateAsync(deleting.id), () => {
            toast({ title: t("admin.roles.deleted", { name: deleting.name }) });
            setDeleting(null);
          })
        }
      />
    </Page>
  );
}

/** Create a role, or change one. The Admin role shows what it has and takes only a new name. */
function RoleDialog({ role, libraries, onClose }: { role?: Role; libraries: Library[]; onClose: () => void }) {
  const { t } = useTranslation();
  const can = useAccess();
  const create = useCreateRole();
  const update = useUpdateRole();
  const admin = role?.builtin === "admin";
  const [name, setName] = useState(role?.name ?? "");
  const [access, setAccess] = useState<"all" | "some">(role?.allLibraries === false ? "some" : "all");
  const [libraryIds, setLibraryIds] = useState<number[]>(role?.libraryIds ?? []);
  const [fileDetails, setFileDetails] = useState(role?.fileDetails ?? true);
  const [playlists, setPlaylists] = useState(role?.playlists ?? true);
  const [remoteStreams, setRemoteStreams] = useState(String(role?.remoteStreams ?? 0));
  const [permissions, setPermissions] = useState<Permission[]>(PERMISSIONS.filter((p) => role?.permissions.includes(p)));
  const [areas, setAreas] = useState<SettingsArea[]>(role?.settingsAreas ?? []);
  const [chooseTheme, setChooseTheme] = useState(role?.chooseTheme ?? true);
  const [themeAccess, setThemeAccess] = useState<"all" | "some">(role?.allThemes === false ? "some" : "all");
  const [themeIds, setThemeIds] = useState<string[]>(role?.themeIds ?? []);
  const [languages, setLanguages] = useState<LanguageDefaults>(role?.languages ?? NO_LANGUAGES);
  const themes = useThemes().data?.themes ?? [];
  const [errors, setErrors] = useState<{ name?: string; remoteStreams?: string; form?: string }>({});
  const pending = create.isPending || update.isPending;
  // Managing libraries means every library: nothing to choose.
  const everyLibrary = permissions.includes("manage_libraries");
  const allLibraries = everyLibrary || access === "all";

  const submit = (e: FormEvent) => {
    e.preventDefault();
    const trimmed = name.trim();
    const errs: typeof errors = {};
    if (!trimmed) errs.name = t("admin.roles.nameRequired");
    else if (trimmed.length > MAX_NAME) errs.name = t("admin.roles.nameTooLong", { max: MAX_NAME });
    const remote = Number(remoteStreams.trim());
    if (!admin && (remoteStreams.trim() === "" || !Number.isInteger(remote) || remote < 0 || remote > MAX_REMOTE_STREAMS))
      errs.remoteStreams = t("admin.roles.remoteStreamsInvalid", { max: MAX_REMOTE_STREAMS });
    setErrors(errs);
    if (Object.keys(errs).length) return;
    const body = {
      name: trimmed,
      allLibraries,
      libraryIds: allLibraries ? [] : libraryIds,
      fileDetails,
      permissions,
      settingsAreas: areas,
      chooseTheme,
      allThemes: themeAccess === "all",
      themeIds,
      languages,
      playlists,
      remoteStreams: remote,
    };
    const failed = (err: unknown) =>
      setErrors(
        isApiError(err, 409)
          ? { name: t("admin.roles.nameTaken") }
          : isApiError(err, 400)
            ? { form: t("admin.roles.rejected", { reason: err.message }) }
            : isApiError(err, 403)
              ? { form: t("admin.roles.beyondYouSave") }
              : { form: errorText(err) },
      );
    if (role)
      settle(
        update.mutateAsync(admin ? { id: role.id, name: trimmed } : { id: role.id, ...body }),
        () => {
          toast({ title: t("admin.roles.saved", { name: trimmed }) });
          onClose();
        },
        failed,
      );
    else
      settle(
        create.mutateAsync(body),
        () => {
          toast({ title: t("admin.roles.created", { name: trimmed }) });
          onClose();
        },
        failed,
      );
  };

  return (
    <Dialog open onOpenChange={(o) => !o && onClose()} title={role ? t("admin.roles.editTitle", { name: role.name }) : t("admin.roles.add")} wide>
      <Form onSubmit={submit}>
        <Field label={t("admin.roles.name")} error={errors.name}>
          {(p) => <TextInput {...p} value={name} onChange={(e) => setName(e.target.value)} maxLength={MAX_NAME} autoComplete="off" autoFocus />}
        </Field>
        {admin && role ? (
          <>
            <Notice>{t("admin.roles.adminNote")}</Notice>
            <Facts>
              <dt>{t("admin.roles.libraries")}</dt>
              <dd>{t("admin.users.allLibraries")}</dd>
              <dt>{t("admin.roles.detailsLabel")}</dt>
              <dd>{t("admin.roles.detailsShown")}</dd>
              <dt>{t("admin.roles.playlists")}</dt>
              <dd>{t("admin.roles.playlistsOn")}</dd>
              <dt>{t("admin.roles.remoteStreams")}</dt>
              <dd>{t("admin.roles.remoteStreamsNoLimit")}</dd>
              <dt>{t("admin.roles.manageLabel")}</dt>
              <dd>{MANAGES.map((m) => t(SHORT[m])).join(", ")}</dd>
              <dt>{t("admin.roles.themes")}</dt>
              <dd>{t("admin.roles.themesAny")}</dd>
              <dt>{t("languages.title")}</dt>
              <dd>{t("languages.none")}</dd>
            </Facts>
            <EveryArea />
          </>
        ) : (
          <>
            <RadioGroup<"all" | "some">
              label={t("admin.roles.libraries")}
              value={allLibraries ? "all" : "some"}
              onValueChange={setAccess}
              options={[
                { value: "all", label: t("admin.roles.librariesAll") },
                { value: "some", label: t("admin.roles.librariesSome"), disabled: everyLibrary, description: everyLibrary ? t("admin.roles.librariesLocked") : undefined },
              ]}
            />
            {!allLibraries && <LibraryChecklist libraries={libraries} ids={libraryIds} onChange={setLibraryIds} />}
            <Switch label={t("admin.roles.fileDetails")} description={t("admin.roles.fileDetailsHelp")} checked={fileDetails} onCheckedChange={setFileDetails} />
            <Switch label={t("admin.roles.playlists")} description={t("admin.roles.playlistsHelp")} checked={playlists} onCheckedChange={setPlaylists} />
            <Field label={t("admin.roles.remoteStreams")} helper={t("admin.roles.remoteStreamsHelp")} error={errors.remoteStreams}>
              {(p) => (
                <TextInput
                  {...p}
                  type="number"
                  inputMode="numeric"
                  min={0}
                  max={MAX_REMOTE_STREAMS}
                  step={1}
                  value={remoteStreams}
                  onChange={(e) => setRemoteStreams(e.target.value)}
                />
              )}
            </Field>
            <Switch label={t("admin.roles.chooseTheme")} description={t("admin.roles.chooseThemeHelp")} checked={chooseTheme} onCheckedChange={setChooseTheme} />
            {chooseTheme && (
              <RadioGroup<"all" | "some">
                label={t("admin.roles.themesLabel")}
                value={themeAccess}
                onValueChange={setThemeAccess}
                options={[
                  { value: "all", label: t("admin.roles.themesAll") },
                  { value: "some", label: t("admin.roles.themesSome") },
                ]}
              />
            )}
            {chooseTheme && themeAccess === "some" && (
              <div className={s.checklist} data-role-themes="">
                {themes.map((theme) => (
                  <Checkbox
                    key={theme.id}
                    label={themeName(t, theme)}
                    checked={themeIds.includes(theme.id)}
                    onCheckedChange={(on) => setThemeIds((ids) => (on ? [...ids.filter((x) => x !== theme.id), theme.id] : ids.filter((x) => x !== theme.id)))}
                  />
                ))}
              </div>
            )}
            <fieldset className={s.paths} data-role-languages="">
              <legend className={s.legend}>{t("languages.title")}</legend>
              <p className={shared.mutedSmall}>{t("languages.roleHelp")}</p>
              <LanguageDefaultsFields value={languages} onChange={setLanguages} />
            </fieldset>
            <fieldset className={s.paths}>
              <legend className={s.legend}>{t("admin.roles.manageLabel")}</legend>
              <p className={shared.mutedSmall}>{t("admin.roles.manageHelp")}</p>
              {PERMISSIONS.map((p) => {
                // Held already or not, a permission the signed-in user lacks isn't theirs to give.
                const mine = can(p);
                return (
                  <Checkbox
                    key={p}
                    label={t(LABEL[p])}
                    description={mine ? t(HELP[p]) : t("admin.roles.cantGrant")}
                    disabled={!mine}
                    checked={permissions.includes(p)}
                    onCheckedChange={(on) => setPermissions((held) => (on ? [...held.filter((x) => x !== p), p] : held.filter((x) => x !== p)))}
                  />
                );
              })}
              <AreaChecklist value={areas} onChange={(area, on) => setAreas((held) => SETTINGS_AREAS.filter((a) => (a === area ? on : held.includes(a))))} />
            </fieldset>
          </>
        )}
        <FormError>{errors.form}</FormError>
        <div className={s.formActions}>
          <Button variant="ghost" onClick={onClose}>
            {t("common.cancel")}
          </Button>
          <Button type="submit" variant="primary" loading={pending}>
            {role ? t("common.save") : t("admin.roles.create")}
          </Button>
        </div>
      </Form>
    </Dialog>
  );
}
