import { Copy, Mail, Plus } from "lucide-react";
import { useId, useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { useInviteMutations, useInvites, type Invite, type InviteCreated } from "@/api/account";
import { isApiError } from "@/api/client";
import { useLibraries } from "@/api/queries";
import { useRoles, type LibraryAccess } from "@/api/roles";
import { Badge } from "@/components/Badge";
import { Button } from "@/components/Button";
import { ConfirmDialog, Dialog } from "@/components/Dialog";
import { Field, FieldRow, Form, FormError, TextInput } from "@/components/Field";
import { Icon } from "@/components/Icon";
import { Section } from "@/components/Page";
import { Delayed, SkeletonText } from "@/components/Skeleton";
import { SpokenLabel } from "@/components/SpokenLabel";
import { ErrorState } from "@/components/States";
import { toast } from "@/components/Toast";
import { errorText } from "@/lib/errors";
import { formatDate, joinMeta } from "@/lib/format";
import { usePermissions } from "@/lib/session";
import { settle } from "@/lib/settle";
import { useStillMounted } from "@/lib/useStillMounted";
import shared from "@/styles/shared.module.css";
import s from "./Admin.module.css";
import { hasFullAccess, LibraryAccessFields, RoleField } from "./RoleFields";
import "@/i18n/admin";

/**
 * Invites (Server → Users, DESIGN.md §11): links that let people create their own account,
 * with the role it gets, the libraries it sees, how many accounts and for how long. The link
 * is shown once.
 */
export function InvitesSection() {
  const { t } = useTranslation();
  const invites = useInvites();
  const { revoke } = useInviteMutations();
  const [creating, setCreating] = useState(false);
  const [revoking, setRevoking] = useState<Invite | null>(null);
  const list = invites.data ?? [];
  /** The button's label, read out with the invite's note or email so each one differs. */
  const revokeLabel = (inv: Invite) => {
    const label = inv.usable ? t("admin.invites.revoke") : t("admin.invites.remove");
    const name = inv.note || inv.email;
    if (!name) return label;
    return <SpokenLabel spoken={inv.usable ? t("admin.invites.revokeNamed", { name }) : t("admin.invites.removeNamed", { name })}>{label}</SpokenLabel>;
  };

  return (
    <Section
      title={t("admin.invites.title")}
      id="invites-title"
      actions={
        <span id="setting-invite">
          <Button icon={Plus} onClick={() => setCreating(true)}>
            {t("admin.invites.create")}
          </Button>
        </span>
      }
    >
      {invites.error && !invites.data ? (
        <ErrorState error={invites.error} onRetry={() => void invites.refetch()} />
      ) : !invites.data ? (
        <Delayed>
          <SkeletonText lines={2} />
        </Delayed>
      ) : list.length === 0 ? (
        <p className={shared.mutedSmall}>{t("admin.invites.empty")}</p>
      ) : (
        <ul className={s.list}>
          {list.map((inv) => (
            <li key={inv.id} className={s.listItem}>
              <Icon icon={Mail} size="lg" className={s.listIcon} />
              <div className={s.listMain}>
                <div className={s.listTitle}>
                  <h3 className={s.listName}>{inv.note || inv.email || t("admin.invites.untitled")}</h3>
                  <StatusBadge invite={inv} />
                </div>
                <p className={shared.mutedSmall}>
                  {joinMeta([
                    inv.note ? inv.email : null,
                    t("admin.invites.uses", { uses: inv.uses, max: inv.maxUses }),
                    inv.usable
                      ? t("admin.invites.expires", { when: formatDate(inv.expiresAt) })
                      : inv.uses < inv.maxUses
                        ? t("admin.invites.expired", { when: formatDate(inv.expiresAt) })
                        : null,
                    t("admin.invites.role", { role: inv.roleName }),
                    inv.allLibraries ? t("admin.users.allLibraries") : t("admin.users.libraryCount", { count: inv.libraryIds.length }),
                  ])}
                </p>
              </div>
              <div className={s.listActions}>
                <Button size="sm" variant="danger" onClick={() => setRevoking(inv)}>
                  {revokeLabel(inv)}
                </Button>
              </div>
            </li>
          ))}
        </ul>
      )}
      {creating && <InviteDialog onClose={() => setCreating(false)} />}
      <ConfirmDialog
        open={revoking !== null}
        onOpenChange={(o) => {
          if (!o) {
            setRevoking(null);
            revoke.reset();
          }
        }}
        title={revoking?.usable ? t("admin.invites.revokeTitle") : t("admin.invites.removeTitle")}
        consequence={revoking?.usable ? t("admin.invites.revokeBody") : t("admin.invites.removeBody")}
        confirmLabel={revoking?.usable ? t("admin.invites.revoke") : t("admin.invites.remove")}
        busy={revoke.isPending}
        error={revoke.error ? <FormError>{errorText(revoke.error)}</FormError> : null}
        onConfirm={() =>
          revoking &&
          settle(revoke.mutateAsync(revoking.id), () => {
            toast({ title: revoking.usable ? t("admin.invites.revoked") : t("admin.invites.removed") });
            setRevoking(null);
          })
        }
      />
    </Section>
  );
}

function StatusBadge({ invite }: { invite: Invite }) {
  const { t } = useTranslation();
  if (invite.usable) return <Badge tone="success">{t("admin.invites.usable")}</Badge>;
  if (invite.uses >= invite.maxUses) return <Badge>{t("admin.invites.usedUp")}</Badge>;
  return <Badge tone="warning">{t("admin.invites.expiredBadge")}</Badge>;
}

async function copyText(text: string, done: string, failed: string) {
  try {
    await navigator.clipboard.writeText(text);
    toast({ title: done });
  } catch {
    toast({ title: failed, tone: "error" });
  }
}

const clampInt = (v: string, min: number, max: number) => {
  const n = Number(v);
  return Number.isInteger(n) && n >= min && n <= max ? n : null;
};

/** Make an invite, then show its link (only now) and whether the email went out. */
function InviteDialog({ onClose }: { onClose: () => void }) {
  const { t } = useTranslation();
  const formId = useId();
  const can = usePermissions();
  const libraries = useLibraries().data ?? [];
  const roles = useRoles().data;
  const { create } = useInviteMutations();
  const stillOpen = useStillMounted();
  const [email, setEmail] = useState("");
  const [note, setNote] = useState("");
  // The default role (what open sign-up gives too) until another is picked.
  const [pickedRole, setPickedRole] = useState<number | undefined>(undefined);
  const roleId = pickedRole ?? roles?.find((r) => r.builtin === "default")?.id;
  const role = roles?.find((r) => r.id === roleId);
  const [access, setAccess] = useState<LibraryAccess>("role");
  const [libraryIds, setLibraryIds] = useState<number[]>([]);
  const [maxUses, setMaxUses] = useState("1");
  const [days, setDays] = useState("7");
  const [errors, setErrors] = useState<{ email?: string; maxUses?: string; days?: string; form?: string }>({});
  const [created, setCreated] = useState<InviteCreated | null>(null);

  const submit = (e: FormEvent) => {
    e.preventDefault();
    const errs: typeof errors = {};
    const uses = clampInt(maxUses.trim(), 1, 100);
    const expires = clampInt(days.trim(), 1, 90);
    if (email.trim() && !/^[^\s@]+@[^\s@]+$/.test(email.trim())) errs.email = t("me.emailInvalid");
    if (uses === null) errs.maxUses = t("settings.between", { min: 1, max: 100 });
    if (expires === null) errs.days = t("settings.between", { min: 1, max: 90 });
    setErrors(errs);
    if (Object.keys(errs).length || uses === null || expires === null) return;
    // A role with full library access takes no list of the accounts' own.
    const libraryAccess: LibraryAccess = role && hasFullAccess(role) ? "role" : access;
    settle(
      create.mutateAsync({
        email: email.trim() || null,
        note: note.trim(),
        roleId,
        libraryAccess,
        libraryIds: libraryAccess === "role" ? [] : libraryIds,
        maxUses: uses,
        expiresInDays: expires,
      }),
      setCreated,
      (err) => {
        const form = isApiError(err, 400) ? t("admin.invites.rejected", { reason: err.message }) : errorText(err);
        if (stillOpen()) setErrors({ form });
        else toast({ title: form, tone: "error" });
      },
    );
  };

  if (created) {
    const link = created.link ?? `${location.origin}/signup?invite=${encodeURIComponent(created.token)}`;
    return (
      <Dialog
        open
        onOpenChange={(o) => !o && onClose()}
        title={t("admin.invites.createdTitle")}
        description={t("admin.invites.createdBody")}
        footer={
          <Button variant="primary" onClick={onClose}>
            {t("security.done")}
          </Button>
        }
      >
        <div className={s.inviteResult}>
          <Field label={t("admin.invites.link")}>
            {(p) => (
              <div className={s.linkRow}>
                <TextInput {...p} mono readOnly value={link} onFocus={(e) => e.target.select()} />
                <Button icon={Copy} onClick={() => void copyText(link, t("common.copied"), t("common.copyFailed"))}>
                  {t("admin.invites.copyLink")}
                </Button>
              </div>
            )}
          </Field>
          {created.invite.email &&
            (created.emailed ? (
              <p className={shared.mutedSmall} role="status">
                {t("admin.invites.emailed", { email: created.invite.email })}
              </p>
            ) : (
              <FormError>{t("admin.invites.emailFailed", { email: created.invite.email, reason: created.emailError ?? "" })}</FormError>
            ))}
        </div>
      </Dialog>
    );
  }

  return (
    <Dialog
      open
      onOpenChange={(o) => !o && onClose()}
      title={t("admin.invites.create")}
      description={t("admin.invites.createBody")}
      wide
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            {t("common.cancel")}
          </Button>
          <Button type="submit" form={formId} variant="primary" loading={create.isPending}>
            {t("admin.invites.createButton")}
          </Button>
        </>
      }
    >
      <Form id={formId} onSubmit={submit}>
        <FieldRow>
          <Field label={t("admin.invites.email")} optional={t("common.optional")} helper={t("admin.invites.emailHelp")} error={errors.email}>
            {(p) => (
              <TextInput
                {...p}
                type="email"
                autoComplete="off"
                autoCapitalize="none"
                spellCheck={false}
                value={email}
                onChange={(e) => setEmail(e.target.value)}
                autoFocus
              />
            )}
          </Field>
          <Field label={t("admin.invites.note")} optional={t("common.optional")} helper={t("admin.invites.noteHelp")}>
            {(p) => <TextInput {...p} autoComplete="off" maxLength={200} value={note} onChange={(e) => setNote(e.target.value)} />}
          </Field>
        </FieldRow>
        <RoleField roles={roles} value={roleId} onChange={setPickedRole} can={can} />
        <LibraryAccessFields role={role} libraries={libraries} mode={access} onModeChange={setAccess} ids={libraryIds} onIdsChange={setLibraryIds} />
        <FieldRow>
          <Field label={t("admin.invites.maxUses")} helper={t("admin.invites.maxUsesHelp")} error={errors.maxUses}>
            {(p) => (
              <TextInput {...p} type="number" inputMode="numeric" min={1} max={100} step={1} value={maxUses} onChange={(e) => setMaxUses(e.target.value)} />
            )}
          </Field>
          <Field label={t("admin.invites.days")} helper={t("admin.invites.daysHelp")} error={errors.days}>
            {(p) => <TextInput {...p} type="number" inputMode="numeric" min={1} max={90} step={1} value={days} onChange={(e) => setDays(e.target.value)} />}
          </Field>
        </FieldRow>
        <FormError>{errors.form}</FormError>
      </Form>
    </Dialog>
  );
}
