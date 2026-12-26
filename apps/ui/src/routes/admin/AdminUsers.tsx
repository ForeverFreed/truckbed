import type { User } from "@truckbed/api-client";
import { Check, Ellipsis, Mail, Plus } from "lucide-react";
import type { TFunction } from "i18next";
import { useId, useState, type FormEvent, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Link, useSearchParams } from "react-router";
import { useResetUserMfa } from "@/api/account";
import { ApiError, isApiError } from "@/api/client";
import { useAuthOptions, useLibraries, useSendPasswordReset, useSignOutEverywhere, useUserMutations, useUsers } from "@/api/queries";
import { useRoles, type LibraryAccess } from "@/api/roles";
import { Badge } from "@/components/Badge";
import { Button, IconButton } from "@/components/Button";
import { ConfirmDialog, Dialog } from "@/components/Dialog";
import { Field, FieldRow, Form, FormError, TextInput } from "@/components/Field";
import { Menu, MenuItem, MenuSeparator } from "@/components/Menu";
import { Page } from "@/components/Page";
import { Avatar } from "@/components/ProfileMenu";
import { Delayed, SkeletonText } from "@/components/Skeleton";
import { Select } from "@/components/Select";
import { EmptyState, ErrorState } from "@/components/States";
import { toast } from "@/components/Toast";
import { Checkbox } from "@/components/Toggle";
import { refusedField, usernameError } from "@/lib/accountFields";
import { errorText, refusalText } from "@/lib/errors";
import { formatDate, joinMeta } from "@/lib/format";
import { useReach, useUser } from "@/lib/session";
import { settle } from "@/lib/settle";
import { useStillMounted } from "@/lib/useStillMounted";
import shared from "@/styles/shared.module.css";
import { InvitesSection } from "./Invites";
import { hasFullAccess, LibraryAccessFields, RoleField } from "./RoleFields";
import s from "./Admin.module.css";
import "@/i18n/admin";

/** The inactive periods the list filters by, in months (the server takes these three). */
const INACTIVE = [3, 6, 12] as const;
type Inactive = (typeof INACTIVE)[number] | null;

/** The list's filter, kept in the URL (`?inactive=6`) like the Statistics period. */
function useInactiveFilter(): [Inactive, (months: Inactive) => void] {
  const [params, setParams] = useSearchParams();
  const raw = Number(params.get("inactive"));
  const months = INACTIVE.find((m) => m === raw) ?? null;
  const set = (m: Inactive) =>
    setParams(
      (prev) => {
        const next = new URLSearchParams(prev);
        if (m === null) next.delete("inactive");
        else next.set("inactive", String(m));
        return next;
      },
      { replace: true },
    );
  return [months, set];
}

/**
 * Server → Users: accounts with their role, invites, and (as `children`) the account settings.
 * An account whose role holds something the signed-in user lacks is listed, but can't be
 * changed from here (the server refuses it).
 */
export default function AdminUsers({ children }: { children?: ReactNode }) {
  const { t } = useTranslation();
  const me = useUser();
  const inReach = useReach();
  const hintId = useId();
  const [inactive, setInactive] = useInactiveFilter();
  const users = useUsers(inactive ?? undefined);
  const m = useUserMutations();
  const signOutAll = useSignOutEverywhere();
  const [creating, setCreating] = useState(false);
  const [editing, setEditing] = useState<User | null>(null);
  const [deleting, setDeleting] = useState<User | null>(null);
  const [signingOut, setSigningOut] = useState<User | null>(null);
  const [resettingMfa, setResettingMfa] = useState<User | null>(null);
  const resetMfa = useResetUserMfa();
  const confirmEmail = (u: User) =>
    settle(
      m.update.mutateAsync({ id: u.id, emailVerified: true }),
      () => toast({ title: t("admin.users.emailConfirmed", { name: nameOf(u) }) }),
      (e) => toast({ title: errorText(e), tone: "error" }),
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
      toolbar={
        <div className={s.filter}>
          <Select
            aria-label={t("admin.users.show")}
            value={String(inactive ?? "all")}
            onValueChange={(v) => setInactive(INACTIVE.find((m) => String(m) === v) ?? null)}
            options={[
              { value: "all", label: t("admin.users.showAll") },
              ...INACTIVE.map((months) => ({ value: String(months), label: t("admin.users.inactiveFor", { count: months }) })),
            ]}
          />
        </div>
      }
    >
      {users.error && !users.data ? (
        <ErrorState error={users.error} onRetry={() => void users.refetch()} />
      ) : !users.data ? (
        <Delayed>
          <SkeletonText lines={5} />
        </Delayed>
      ) : users.data.length === 0 && inactive ? (
        <EmptyState title={t("admin.users.noneInactive", { count: inactive })}>{t("admin.users.noneInactiveBody")}</EmptyState>
      ) : (
        <ul className={s.list}>
          {users.data.map((u) => {
            const name = u.displayName || u.username;
            const twoStep = u.totpEnabled || u.passkeys > 0;
            const unconfirmed = Boolean(u.email) && !u.emailVerified;
            const reachable = inReach(u);
            return (
              <li key={u.id} className={s.listItem}>
                <Avatar name={name} src={u.avatarUrl} />
                <div className={s.listMain}>
                  <div className={s.listTitle}>
                    <h2 className={s.listName}>{name}</h2>
                    {u.id === me.id && <Badge>{t("admin.users.you")}</Badge>}
                    <Badge>{u.roleName}</Badge>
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
                      t("admin.users.handle", { username: u.username }),
                      u.email,
                      twoStep ? twoStepText(t, u) : t("admin.users.twoStepOff"),
                      u.allLibraries ? t("admin.users.allLibraries") : t("admin.users.libraryCount", { count: u.libraryIds.length }),
                      t("admin.users.created", { when: formatDate(u.createdAt) }),
                      u.lastActiveAt ? t("admin.users.lastActive", { when: formatDate(u.lastActiveAt) }) : t("admin.users.neverActive"),
                    ])}
                  </p>
                  {!reachable && (
                    <p id={`${hintId}-${u.id}`} className={shared.mutedSmall}>
                      {t("admin.users.beyondYou")}
                    </p>
                  )}
                </div>
                <div className={s.listActions}>
                  <Button size="sm" disabled={!reachable} aria-describedby={reachable ? undefined : `${hintId}-${u.id}`} onClick={() => setEditing(u)}>
                    {t("admin.users.edit")}
                  </Button>
                  {u.id !== me.id && (
                    <Menu
                      trigger={
                        <IconButton
                          icon={Ellipsis}
                          label={t("admin.users.moreFor", { name })}
                          size="sm"
                          disabled={!reachable}
                          aria-describedby={reachable ? undefined : `${hintId}-${u.id}`}
                        />
                      }
                    >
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
          settle(resetMfa.mutateAsync(resettingMfa.id), () => {
            toast({ title: t("admin.users.twoStepReset", { name: nameOf(resettingMfa) }) });
            setResettingMfa(null);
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
          settle(signOutAll.mutateAsync(signingOut.id), () => {
            toast({ title: t("admin.users.signedOut", { name: nameOf(signingOut) }) });
            setSigningOut(null);
          })
        }
      />
      {/* Mounted only while open: each one starts from its own account, or from nothing. */}
      {creating && <UserDialog onClose={() => setCreating(false)} />}
      {editing && <UserDialog key={editing.id} onClose={() => setEditing(null)} user={editing} isSelf={editing.id === me.id} />}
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
          settle(m.remove.mutateAsync(deleting.id), () => {
            toast({ title: t("admin.users.deleted", { name: deleting.displayName || deleting.username }) });
            setDeleting(null);
          })
        }
      />
    </Page>
  );
}

/**
 * Add (no `user`) or edit an account. Your own (`isSelf`) has no email address and no password
 * here: the server takes those only with your current password, which your profile asks for
 * (DESIGN.md §11, Security).
 */
function UserDialog({ onClose, user, isSelf }: { onClose: () => void; user?: User; isSelf?: boolean }) {
  const { t } = useTranslation();
  const me = useUser();
  const libraries = useLibraries().data ?? [];
  const roles = useRoles().data;
  const m = useUserMutations();
  const stillOpen = useStillMounted();
  const [username, setUsername] = useState(user?.username ?? "");
  const [displayName, setDisplayName] = useState(user?.displayName ?? "");
  // A new account starts in the default role until another is picked.
  const [pickedRole, setPickedRole] = useState<number | undefined>(user?.roleId);
  const roleId = pickedRole ?? roles?.find((r) => r.builtin === "default")?.id;
  const role = roles?.find((r) => r.id === roleId);
  const [access, setAccess] = useState<LibraryAccess>(user?.libraryAccess ?? "role");
  // The account's own list (not what it ends up seeing).
  const [libraryIds, setLibraryIds] = useState<number[]>(user?.ownLibraryIds ?? []);
  const [disabled, setDisabled] = useState(user?.disabled ?? false);
  const [password, setPassword] = useState("");
  const [email, setEmail] = useState(user?.email ?? "");
  const [errors, setErrors] = useState<{ username?: string; email?: string; password?: string; form?: string }>({});
  const mutation = user ? m.update : m.create;
  // The server lets only someone in the built-in Admin role change their own role.
  const ownRoleLocked = Boolean(isSelf) && roles !== undefined && roles.find((r) => r.id === me.roleId)?.builtin !== "admin";

  const submit = (e: FormEvent) => {
    e.preventDefault();
    const errs: typeof errors = {};
    // An account keeps the username it was made with.
    const badUsername = user ? undefined : usernameError(username.trim());
    if (badUsername) errs.username = badUsername;
    if ((!user || password) && password.length < 8) errs.password = t("auth.passwordTooShort");
    if (email.trim() && !/^[^\s@]+@[^\s@]+$/.test(email.trim())) errs.email = t("me.emailInvalid");
    setErrors(errs);
    if (Object.keys(errs).length) return;
    // A role with full library access takes no list of the account's own.
    const libraryAccess: LibraryAccess = role && hasFullAccess(role) ? "role" : access;
    // Sent only when changed: an admin-set address counts as confirmed.
    const emailChanged = email.trim() !== (user?.email ?? "");
    const shown = displayName || username;
    const saved = () => {
      if (stillOpen()) onClose();
      toast({ title: user ? t("admin.users.saved", { name: shown }) : t("admin.users.createdToast", { name: shown }) });
    };
    const failed = (err: unknown) => {
      const field = refusedField(err);
      const problem: typeof errors =
        isApiError(err, 409)
          ? emailChanged && /email/i.test(err.message)
            ? { email: t("me.emailTaken") }
            : user
              ? { form: t("admin.users.lastAdmin") }
              : { username: t("admin.users.usernameTaken") }
          : isApiError(err, 403)
            ? { form: t("admin.users.beyondYouSave") }
            : field === "email"
              ? { email: t("me.emailInvalid") }
              : { [field ?? "form"]: refusalText(err) };
      if (stillOpen()) setErrors(problem);
      else toast({ title: Object.values(problem)[0] ?? errorText(err), tone: "error" });
    };
    if (user)
      settle(
        m.update.mutateAsync({
          id: user.id,
          displayName: displayName.trim(),
          roleId,
          libraryAccess,
          libraryIds,
          disabled,
          password: password || null,
          ...(emailChanged ? { email: email.trim() } : {}),
        }),
        saved,
        failed,
      );
    else
      settle(
        m.create.mutateAsync({ username: username.trim(), password, displayName: displayName.trim() || null, email: email.trim() || null, roleId, libraryAccess, libraryIds }),
        saved,
        failed,
      );
  };

  return (
    <Dialog open onOpenChange={(o) => !o && onClose()} title={user ? t("admin.users.editTitle", { name: user.displayName || user.username }) : t("admin.users.add")} wide>
      <Form onSubmit={submit}>
        <FieldRow>
          <Field label={t("auth.username")} helper={user ? undefined : t("auth.usernameRule")} error={errors.username}>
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
        {isSelf ? (
          <div className={s.inlineAction}>
            <Button size="sm" asChild>
              <Link to="/settings/profile">{t("admin.users.openProfile")}</Link>
            </Button>
            <p className={shared.mutedSmall}>{t("admin.users.ownSignIn")}</p>
          </div>
        ) : (
          <>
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
          </>
        )}
        {user && <ResetEmail user={user} />}
        <RoleField
          roles={roles}
          value={roleId}
          onChange={setPickedRole}
          locked={ownRoleLocked ? t("admin.users.ownRole") : undefined}
        />
        <LibraryAccessFields role={role} libraries={libraries} mode={access} onModeChange={setAccess} ids={libraryIds} onIdsChange={setLibraryIds} />
        {user && !isSelf && (
          <Checkbox label={t("admin.users.disable")} description={t("admin.users.disableHelp")} checked={disabled} onCheckedChange={setDisabled} />
        )}
        <FormError>{errors.form}</FormError>
        <div className={s.formActions}>
          <Button variant="ghost" onClick={onClose}>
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

/**
 * "Send reset email" beside the user dialog's password field: the reset link goes to the
 * account's saved, confirmed address. Disabled, with the reason, where it can't be sent.
 */
function ResetEmail({ user }: { user: User }) {
  const { t } = useTranslation();
  const hintId = useId();
  const emailLinks = useAuthOptions().data?.emailLinks ?? false;
  const send = useSendPasswordReset();
  const name = user.displayName || user.username;
  const reason = !emailLinks
    ? t("admin.users.resetEmailNoLinks")
    : !user.email
      ? t("admin.users.resetEmailNoAddress")
      : !user.emailVerified
        ? t("admin.users.resetEmailUnconfirmed")
        : user.disabled
          ? t("admin.users.resetEmailDisabled")
          : null;
  const code = (e: unknown) => (e instanceof ApiError ? e.code : "");
  const failed = (e: unknown) =>
    toast({
      title:
        code(e) === "reset_email_recent"
          ? t("admin.users.resetEmailRecent")
          : code(e) === "no_email_address"
            ? t("admin.users.resetEmailNoAddress")
            : code(e) === "email_links_unavailable"
              ? t("admin.users.resetEmailNoLinks")
              : errorText(e),
      tone: "error",
    });
  return (
    <div className={s.inlineAction}>
      <Button
        size="sm"
        icon={Mail}
        disabled={reason !== null}
        aria-describedby={hintId}
        loading={send.isPending}
        onClick={() => settle(send.mutateAsync(user.id), () => toast({ title: t("admin.users.resetEmailSent", { name }) }), failed)}
      >
        {t("admin.users.resetEmail")}
      </Button>
      <p id={hintId} className={shared.mutedSmall}>
        {reason ?? t("admin.users.resetEmailHelp", { email: user.email ?? "" })}
      </p>
    </div>
  );
}
