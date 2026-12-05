import type { Role, User } from "@truckbed/api-client";
import { Check, Ellipsis, Plus } from "lucide-react";
import type { TFunction } from "i18next";
import { useState, type FormEvent, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { useResetUserMfa } from "@/api/account";
import { isApiError } from "@/api/client";
import { useLibraries, useSignOutEverywhere, useUserMutations, useUsers } from "@/api/queries";
import { Badge } from "@/components/Badge";
import { Button, IconButton } from "@/components/Button";
import { ConfirmDialog, Dialog } from "@/components/Dialog";
import { Field, FieldRow, Form, FormError, TextInput } from "@/components/Field";
import { Menu, MenuItem, MenuSeparator } from "@/components/Menu";
import { Page } from "@/components/Page";
import { Avatar } from "@/components/ProfileMenu";
import { Delayed, SkeletonText } from "@/components/Skeleton";
import { ErrorState } from "@/components/States";
import { toast } from "@/components/Toast";
import { Checkbox, RadioGroup } from "@/components/Toggle";
import { errorText } from "@/lib/errors";
import { formatDate, joinMeta } from "@/lib/format";
import { useUser } from "@/lib/session";
import shared from "@/styles/shared.module.css";
import { InvitesSection } from "./Invites";
import s from "./Admin.module.css";
import "@/i18n/admin";

/** Server → Users: accounts, and (as `children`) the account settings. */
export default function AdminUsers({ children }: { children?: ReactNode }) {
  const { t } = useTranslation();
  const me = useUser();
  const users = useUsers();
  const m = useUserMutations();
  const signOutAll = useSignOutEverywhere();
  const [creating, setCreating] = useState(false);
  const [editing, setEditing] = useState<User | null>(null);
  const [deleting, setDeleting] = useState<User | null>(null);
  const [signingOut, setSigningOut] = useState<User | null>(null);
  const [resettingMfa, setResettingMfa] = useState<User | null>(null);
  const resetMfa = useResetUserMfa();
  const confirmEmail = (u: User) =>
    m.update.mutate(
      { id: u.id, emailVerified: true },
      {
        onSuccess: () => toast({ title: t("admin.users.emailConfirmed", { name: nameOf(u) }) }),
        onError: (e) => toast({ title: errorText(e), tone: "error" }),
      },
    );
  const nameOf = (u: User | null) => u?.displayName || u?.username || "";

  return (
    <Page
      title={t("nav.adminUsers")}
      actions={
        // Secondary: the settings' Save is the page's one primary action (DESIGN.md §6.1).
        <span id="setting-add-user">
          <Button icon={Plus} onClick={() => setCreating(true)}>
            {t("admin.users.add")}
          </Button>
        </span>
      }
    >
      {users.error && !users.data ? (
        <ErrorState error={users.error} onRetry={() => void users.refetch()} />
      ) : !users.data ? (
        <Delayed>
          <SkeletonText lines={5} />
        </Delayed>
      ) : (
        <ul className={s.list}>
          {users.data.map((u) => {
            const name = u.displayName || u.username;
            const twoStep = u.totpEnabled || u.passkeys > 0;
            const unconfirmed = Boolean(u.email) && !u.emailVerified;
            return (
              <li key={u.id} className={s.listItem}>
                <Avatar name={name} src={u.avatarUrl} />
                <div className={s.listMain}>
                  <div className={s.listTitle}>
                    <h2 className={s.listName}>{name}</h2>
                    {u.id === me.id && <Badge>{t("admin.users.you")}</Badge>}
                    {u.role === "admin" && <Badge>{t("admin.users.admin")}</Badge>}
                    {u.disabled && <Badge tone="warning">{t("admin.users.disabled")}</Badge>}
                    {u.awaitingEmail ? (
                      <Badge tone="warning">{t("admin.users.awaitingEmail")}</Badge>
                    ) : (
                      unconfirmed && <Badge>{t("admin.users.emailNotConfirmed")}</Badge>
                    )}
                    {twoStep && (
                      <Badge tone="success" icon={Check}>
                        {t("admin.users.twoStepOn")}
                      </Badge>
                    )}
                  </div>
                  <p className={shared.mutedSmall}>
                    {joinMeta([
                      `@${u.username}`,
                      u.email,
                      twoStep ? twoStepText(t, u) : t("admin.users.twoStepOff"),
                      u.role === "admin" || u.allLibraries ? t("admin.users.allLibraries") : t("admin.users.libraryCount", { count: u.libraryIds.length }),
                      t("admin.users.created", { when: formatDate(u.createdAt) }),
                    ])}
                  </p>
                </div>
                <div className={s.listActions}>
                  <Button size="sm" onClick={() => setEditing(u)}>
                    {t("admin.users.edit")}
                  </Button>
                  {u.id !== me.id && (
                    <Menu trigger={<IconButton icon={Ellipsis} label={t("admin.users.moreFor", { name })} size="sm" />}>
                      <MenuItem onSelect={() => setEditing(u)}>{t("admin.users.edit")}</MenuItem>
                      {unconfirmed && <MenuItem onSelect={() => confirmEmail(u)}>{t("admin.users.confirmEmail")}</MenuItem>}
                      <MenuItem onSelect={() => setSigningOut(u)}>{t("admin.users.signOutEverywhere")}</MenuItem>
                      {twoStep && <MenuItem onSelect={() => setResettingMfa(u)}>{t("admin.users.resetTwoStep")}</MenuItem>}
                      <MenuSeparator />
                      <MenuItem danger onSelect={() => setDeleting(u)}>
                        {t("admin.users.delete")}
                      </MenuItem>
                    </Menu>
                  )}
                </div>
              </li>
            );
          })}
        </ul>
      )}
      <InvitesSection />
      {children}
      <ConfirmDialog
        open={resettingMfa !== null}
        onOpenChange={(o) => {
          if (!o) {
            setResettingMfa(null);
            resetMfa.reset();
          }
        }}
        title={t("admin.users.resetTwoStepTitle", { name: nameOf(resettingMfa) })}
        consequence={t("admin.users.resetTwoStepBody")}
        confirmLabel={t("admin.users.resetTwoStep")}
        busy={resetMfa.isPending}
        error={resetMfa.error ? <FormError>{errorText(resetMfa.error)}</FormError> : null}
        onConfirm={() =>
          resettingMfa &&
          resetMfa.mutate(resettingMfa.id, {
            onSuccess: () => {
              toast({ title: t("admin.users.twoStepReset", { name: nameOf(resettingMfa) }) });
              setResettingMfa(null);
            },
          })
        }
      />
      <ConfirmDialog
        open={signingOut !== null}
        onOpenChange={(o) => {
          if (!o) {
            setSigningOut(null);
            signOutAll.reset();
          }
        }}
        title={t("admin.users.signOutTitle", { name: nameOf(signingOut) })}
        consequence={t("admin.users.signOutConsequence")}
        confirmLabel={t("admin.users.signOutEverywhere")}
        busy={signOutAll.isPending}
        error={signOutAll.error ? <FormError>{errorText(signOutAll.error)}</FormError> : null}
        onConfirm={() =>
          signingOut &&
          signOutAll.mutate(signingOut.id, {
            onSuccess: () => {
              toast({ title: t("admin.users.signedOut", { name: nameOf(signingOut) }) });
              setSigningOut(null);
            },
          })
        }
      />
      <UserDialog open={creating} onOpenChange={setCreating} />
      <UserDialog key={editing?.id ?? "none"} open={editing !== null} onOpenChange={(o) => !o && setEditing(null)} user={editing ?? undefined} isSelf={editing?.id === me.id} />
      <ConfirmDialog
        open={deleting !== null}
        onOpenChange={(o) => {
          if (!o) {
            setDeleting(null);
            m.remove.reset();
          }
        }}
        title={t("admin.users.deleteTitle", { name: deleting?.displayName || deleting?.username || "" })}
        consequence={t("admin.users.deleteConsequence")}
        confirmLabel={t("admin.users.delete")}
        busy={m.remove.isPending}
        error={
          m.remove.error ? (
            <FormError>{isApiError(m.remove.error, 409) ? t("admin.users.cantDeleteLastAdmin") : errorText(m.remove.error)}</FormError>
          ) : null
        }
        onConfirm={() =>
          deleting &&
          m.remove.mutate(deleting.id, {
            onSuccess: () => {
              toast({ title: t("admin.users.deleted", { name: deleting.displayName || deleting.username }) });
              setDeleting(null);
            },
          })
        }
      />
    </Page>
  );
}

function UserDialog({ open, onOpenChange, user, isSelf }: { open: boolean; onOpenChange: (open: boolean) => void; user?: User; isSelf?: boolean }) {
  const { t } = useTranslation();
  const libraries = useLibraries().data ?? [];
  const m = useUserMutations();
  const [username, setUsername] = useState(user?.username ?? "");
  const [displayName, setDisplayName] = useState(user?.displayName ?? "");
  const [role, setRole] = useState<Role>(user?.role ?? "user");
  const [access, setAccess] = useState<"all" | "some">(user?.allLibraries === false ? "some" : "all");
  const [libraryIds, setLibraryIds] = useState<number[]>(user?.libraryIds ?? []);
  const [disabled, setDisabled] = useState(user?.disabled ?? false);
  const [password, setPassword] = useState("");
  const [email, setEmail] = useState(user?.email ?? "");
  const [errors, setErrors] = useState<{ username?: string; email?: string; password?: string; form?: string }>({});
  const mutation = user ? m.update : m.create;

  const submit = (e: FormEvent) => {
    e.preventDefault();
    const errs: typeof errors = {};
    if (!user && !username.trim()) errs.username = t("auth.usernameRequired");
    if ((!user || password) && password.length < 8) errs.password = t("auth.passwordTooShort");
    if (email.trim() && !/^[^\s@]+@[^\s@]+$/.test(email.trim())) errs.email = t("me.emailInvalid");
    setErrors(errs);
    if (Object.keys(errs).length) return;
    const allLibraries = access === "all";
    // Sent only when changed: an admin-set address counts as confirmed.
    const emailChanged = email.trim() !== (user?.email ?? "");
    const handlers = {
      onSuccess: () => {
        onOpenChange(false);
        toast({ title: user ? t("admin.users.saved", { name: displayName || username }) : t("admin.users.createdToast", { name: displayName || username }) });
      },
      onError: (err: unknown) =>
        setErrors(
          isApiError(err, 409)
            ? emailChanged && /email/i.test(err.message)
              ? { email: t("me.emailTaken") }
              : user
                ? { form: errorText(err) }
                : { username: t("admin.users.usernameTaken") }
            : isApiError(err, 400) && emailChanged
              ? { email: t("me.emailInvalid") }
              : { form: errorText(err) },
        ),
    };
    if (user)
      m.update.mutate(
        {
          id: user.id,
          displayName: displayName.trim(),
          role,
          allLibraries,
          libraryIds,
          disabled,
          password: password || null,
          ...(emailChanged ? { email: email.trim() } : {}),
        },
        handlers,
      );
    else
      m.create.mutate(
        { username: username.trim(), password, displayName: displayName.trim() || null, email: email.trim() || null, role, allLibraries, libraryIds },
        handlers,
      );
  };

  return (
    <Dialog open={open} onOpenChange={onOpenChange} title={user ? t("admin.users.editTitle", { name: user.displayName || user.username }) : t("admin.users.add")} wide>
      <Form onSubmit={submit}>
        <FieldRow>
          <Field label={t("auth.username")} error={errors.username}>
            {(p) => (
              <TextInput
                {...p}
                value={username}
                onChange={(e) => setUsername(e.target.value)}
                autoComplete="off"
                autoCapitalize="none"
                spellCheck={false}
                disabled={Boolean(user)}
                autoFocus={!user}
              />
            )}
          </Field>
          <Field label={t("setup.displayName")} optional={t("common.optional")}>
            {(p) => <TextInput {...p} value={displayName} onChange={(e) => setDisplayName(e.target.value)} autoFocus={Boolean(user)} />}
          </Field>
        </FieldRow>
        <Field label={t("me.email")} optional={t("common.optional")} helper={t("admin.users.emailHelp")} error={errors.email}>
          {(p) => (
            <TextInput
              {...p}
              type="email"
              value={email}
              onChange={(e) => setEmail(e.target.value)}
              autoComplete="off"
              autoCapitalize="none"
              spellCheck={false}
            />
          )}
        </Field>
        <Field
          label={user ? t("admin.users.resetPassword") : t("auth.password")}
          optional={user ? t("common.optional") : undefined}
          helper={user ? t("admin.users.resetPasswordHelp") : t("auth.passwordHelp")}
          error={errors.password}
        >
          {(p) => <TextInput {...p} type="password" autoComplete="new-password" value={password} onChange={(e) => setPassword(e.target.value)} />}
        </Field>
        <RadioGroup<Role>
          label={t("admin.users.role")}
          value={role}
          onValueChange={setRole}
          disabled={isSelf}
          options={[
            { value: "user", label: t("admin.users.roleUser"), description: t("admin.users.roleUserHelp") },
            { value: "admin", label: t("admin.users.roleAdmin"), description: t("admin.users.roleAdminHelp") },
          ]}
        />
        {role === "user" && (
          <>
            <RadioGroup<"all" | "some">
              label={t("admin.users.access")}
              value={access}
              onValueChange={setAccess}
              options={[
                { value: "all", label: t("admin.users.accessAll") },
                { value: "some", label: t("admin.users.accessSome") },
              ]}
            />
            {access === "some" && (
              <div className={s.checklist}>
                {libraries.length === 0 && <p className={shared.mutedSmall}>{t("admin.users.noLibraries")}</p>}
                {libraries.map((lib) => (
                  <Checkbox
                    key={lib.id}
                    label={lib.name}
                    checked={libraryIds.includes(lib.id)}
                    onCheckedChange={(c) => setLibraryIds((ids) => (c ? [...ids, lib.id] : ids.filter((x) => x !== lib.id)))}
                  />
                ))}
              </div>
            )}
          </>
        )}
        {user && !isSelf && (
          <Checkbox label={t("admin.users.disable")} description={t("admin.users.disableHelp")} checked={disabled} onCheckedChange={setDisabled} />
        )}
        <FormError>{errors.form}</FormError>
        <div className={s.formActions}>
          <Button variant="ghost" onClick={() => onOpenChange(false)}>
            {t("common.cancel")}
          </Button>
          <Button type="submit" variant="primary" loading={mutation.isPending}>
            {user ? t("common.save") : t("admin.users.create")}
          </Button>
        </div>
      </Form>
    </Dialog>
  );
}
/** "Two-step: authenticator app, 2 passkeys". */
function twoStepText(t: TFunction, u: User): string {
  const parts = [u.totpEnabled ? t("admin.users.twoStepApp") : null, u.passkeys > 0 ? t("admin.users.passkeys", { count: u.passkeys }) : null];
  return t("admin.users.twoStepWith", { methods: parts.filter(Boolean).join(", ") });
}
