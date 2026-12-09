import { useQueryClient } from "@tanstack/react-query";
import { Check, Copy, Download, KeyRound, Pencil, ShieldCheck, Smartphone, Trash2 } from "lucide-react";
import { useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import {
  finishPasskeyRegistration,
  startPasskeyRegistration,
  usePasskeyMutations,
  usePasskeys,
  useRefreshSecurity,
  useTotpMutations,
  useTotpStatus,
  type Passkey,
  type TotpSetup,
} from "@/api/account";
import { hasCode, isApiError } from "@/api/client";
import { keys } from "@/api/keys";
import { Badge } from "@/components/Badge";
import { Button } from "@/components/Button";
import { CopyValue } from "@/components/CopyValue";
import { ConfirmDialog, Dialog } from "@/components/Dialog";
import { Field, Form, FormError, TextInput } from "@/components/Field";
import { Icon } from "@/components/Icon";
import { Page, Section } from "@/components/Page";
import { PasswordConfirmDialog } from "@/components/PasswordConfirmDialog";
import { Delayed, SkeletonText } from "@/components/Skeleton";
import { SpokenLabel } from "@/components/SpokenLabel";
import { ErrorState } from "@/components/States";
import { toast } from "@/components/Toast";
import { Checkbox } from "@/components/Toggle";
import { errorText, tooManyText } from "@/lib/errors";
import { formatDate, joinMeta } from "@/lib/format";
import { useUser } from "@/lib/session";
import { settle } from "@/lib/settle";
import { createPasskey, PasskeyCancelled, webauthnAvailable } from "@/lib/webauthn";
import { browserName } from "@/routes/Login";
import shared from "@/styles/shared.module.css";
import s from "./Security.module.css";
import "@/i18n/account";

/**
 * My settings → Security (DESIGN.md §11): two-step sign-in with an authenticator app (QR code,
 * recovery codes) and passkeys. Every change asks for the current password first. The forced
 * setup screen reuses both sections.
 */
export default function SecurityPage() {
  const { t } = useTranslation();
  return (
    <Page title={t("security.title")}>
      <AuthenticatorSection />
      <PasskeySection />
    </Page>
  );
}

// ---- authenticator app -------------------------------------------------------------------

export function AuthenticatorSection({ forced }: { forced?: boolean }) {
  const { t } = useTranslation();
  const status = useTotpStatus();
  const m = useTotpMutations();
  const refresh = useRefreshSecurity();
  const [dialog, setDialog] = useState<"begin" | "disable" | "codes" | null>(null);
  const [setup, setSetup] = useState<TotpSetup | null>(null);
  const [codes, setCodes] = useState<string[] | null>(null);
  const enabled = status.data?.enabled ?? false;

  let body;
  if (codes)
    body = (
      <RecoveryCodes
        codes={codes}
        onDone={() => {
          setCodes(null);
          void refresh();
        }}
      />
    );
  else if (setup)
    body = (
      <SetupPanel
        setup={setup}
        onCancel={() => setSetup(null)}
        onConfirmed={(c) => {
          setSetup(null);
          setCodes(c);
        }}
      />
    );
  else if (status.error && !status.data) body = <ErrorState error={status.error} onRetry={() => void status.refetch()} />;
  else if (!status.data)
    body = (
      <Delayed>
        <SkeletonText lines={2} />
      </Delayed>
    );
  else
    body = (
      <div className={s.status}>
        <div className={s.statusLine}>
          <Icon icon={Smartphone} size="lg" className={s.statusIcon} />
          <div className={s.statusText}>
            <span className={s.statusName}>
              {t("security.app")}
              {enabled ? (
                <Badge tone="success" icon={Check}>
                  {t("security.on")}
                </Badge>
              ) : (
                <Badge>{t("security.off")}</Badge>
              )}
            </span>
            <span className={shared.muted}>
              {enabled ? t("security.codesLeft", { count: status.data.recoveryCodesLeft }) : t("security.appHelp")}
            </span>
          </div>
        </div>
        <div className={s.actions}>
          {enabled ? (
            <>
              <Button onClick={() => setDialog("codes")}>{t("security.newCodes")}</Button>
              {!forced && (
                <Button variant="danger" onClick={() => setDialog("disable")}>
                  {t("security.turnOff")}
                </Button>
              )}
            </>
          ) : (
            <Button variant={forced ? "primary" : "secondary"} icon={ShieldCheck} onClick={() => setDialog("begin")}>
              {t("security.setUpApp")}
            </Button>
          )}
        </div>
      </div>
    );

  return (
    <Section title={t("security.twoStep")} id="security-two-step">
      <div id="setting-two-step" className={s.stack}>
        {!forced && <p className={shared.muted}>{t("security.twoStepHelp")}</p>}
        {body}
      </div>
      <PasswordConfirmDialog
        open={dialog === "begin"}
        onOpenChange={(o) => !o && setDialog(null)}
        title={t("security.setUpApp")}
        description={t("security.confirmToChange")}
        confirmLabel={t("security.continue")}
        onConfirm={async (password) => setSetup(await m.begin.mutateAsync(password))}
        describeError={(e) => (isApiError(e, 409) ? t("security.alreadyOn") : null)}
      />
      <PasswordConfirmDialog
        open={dialog === "codes"}
        onOpenChange={(o) => !o && setDialog(null)}
        title={t("security.newCodesTitle")}
        description={t("security.newCodesBody")}
        confirmLabel={t("security.newCodes")}
        onConfirm={async (password) => setCodes((await m.recoveryCodes.mutateAsync(password)).codes)}
      />
      <PasswordConfirmDialog
        open={dialog === "disable"}
        onOpenChange={(o) => !o && setDialog(null)}
        title={t("security.turnOffTitle")}
        description={t("security.turnOffBody")}
        confirmLabel={t("security.turnOff")}
        danger
        onConfirm={async (password) => {
          await m.disable.mutateAsync(password);
          toast({ title: t("security.turnedOff") });
        }}
      />
    </Section>
  );
}

/** Scan the QR code (or type the key), then prove it works with a first code. */
function SetupPanel({ setup, onCancel, onConfirmed }: { setup: TotpSetup; onCancel: () => void; onConfirmed: (codes: string[]) => void }) {
  const { t } = useTranslation();
  const { confirm } = useTotpMutations();
  const [code, setCode] = useState("");
  const [error, setError] = useState<string | null>(null);
  const submit = (e: FormEvent) => {
    e.preventDefault();
    const value = code.replace(/\s/g, "");
    if (!/^\d{6}$/.test(value)) return setError(t("auth.codeFormat"));
    setError(null);
    confirm.mutate(value, {
      onSuccess: (r) => onConfirmed(r.codes),
      onError: (err) => setError(hasCode(err, "invalid_code") ? t("auth.codeWrong") : (tooManyText(err) ?? errorText(err))),
    });
  };
  return (
    <div className={s.panel}>
      <ol className={s.steps}>
        <li className={s.step}>
          <p>{t("security.scan")}</p>
          <div className={s.qr}>
            <img className={s.qrImage} src={`data:image/svg+xml;charset=utf-8,${encodeURIComponent(setup.qrSvg)}`} alt={t("security.qrAlt")} />
          </div>
          <p className={shared.muted}>{t("security.cantScan")}</p>
          <CopyValue value={setup.secret} />
        </li>
        <li className={s.step}>
          <Form onSubmit={submit}>
            <Field label={t("security.enterCode")} error={error}>
              {(p) => (
                <div className={s.inline}>
                  <TextInput
                    {...p}
                    mono
                    inputMode="numeric"
                    autoComplete="one-time-code"
                    maxLength={7}
                    value={code}
                    onChange={(e) => setCode(e.target.value)}
                  />
                  <Button type="submit" variant="primary" loading={confirm.isPending}>
                    {t("security.turnOn")}
                  </Button>
                </div>
              )}
            </Field>
          </Form>
        </li>
      </ol>
      <div className={s.actions}>
        <Button variant="ghost" onClick={onCancel}>
          {t("common.cancel")}
        </Button>
      </div>
    </div>
  );
}

/** Recovery codes, shown once: copy or download them, and say so before carrying on. */
function RecoveryCodes({ codes, onDone }: { codes: string[]; onDone: () => void }) {
  const { t } = useTranslation();
  const user = useUser();
  const [saved, setSaved] = useState(false);
  const text = codes.join("\n");
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(text);
      toast({ title: t("common.copied") });
    } catch {
      toast({ title: t("common.copyFailed"), tone: "error" });
    }
  };
  const download = () => {
    const header = t("security.codesFileHeader", { user: user.username, server: location.host });
    const url = URL.createObjectURL(new Blob([`${header}\n\n${text}\n`], { type: "text/plain" }));
    const a = document.createElement("a");
    a.href = url;
    a.download = CODES_FILE;
    a.click();
    window.setTimeout(() => URL.revokeObjectURL(url), 1000);
  };
  return (
    <div className={s.panel} role="region" aria-labelledby="recovery-title">
      <h3 id="recovery-title" className={s.panelTitle}>
        {t("security.codesTitle")}
      </h3>
      <p className={shared.muted}>{t("security.codesBody")}</p>
      <ul className={s.codes} aria-label={t("security.codesTitle")}>
        {codes.map((c) => (
          <li key={c}>{c}</li>
        ))}
      </ul>
      <div className={s.actions}>
        <Button icon={Copy} onClick={() => void copy()}>
          {t("security.copyAll")}
        </Button>
        <Button icon={Download} onClick={download}>
          {t("security.download")}
        </Button>
      </div>
      <Checkbox label={t("security.savedThese")} checked={saved} onCheckedChange={setSaved} />
      <div className={s.actions}>
        <Button variant="primary" disabled={!saved} onClick={onDone}>
          {t("security.done")}
        </Button>
      </div>
    </div>
  );
}

/** Not prose: the downloaded file's name. */
const CODES_FILE = "truckbed-recovery-codes.txt";

// ---- passkeys ------------------------------------------------------------------------------

export function PasskeySection() {
  const { t } = useTranslation();
  const available = webauthnAvailable();
  const list = usePasskeys(available);
  const m = usePasskeyMutations();
  const qc = useQueryClient();
  const refresh = useRefreshSecurity();
  const [adding, setAdding] = useState(false);
  const [name, setName] = useState("");
  const [renaming, setRenaming] = useState<Passkey | null>(null);
  const [removing, setRemoving] = useState<Passkey | null>(null);

  const add = async (password: string): Promise<void | false> => {
    const { ceremony, options } = await startPasskeyRegistration(password);
    let credential;
    try {
      credential = await createPasskey(options);
    } catch (e) {
      // Cancelled in the browser's prompt: back to the dialog, nothing to report.
      if (e instanceof PasskeyCancelled) return false;
      throw e;
    }
    const saved = await finishPasskeyRegistration(ceremony, credential, name.trim() || browserName());
    toast({ title: t("security.passkeyAdded", { name: saved.name }) });
    await qc.invalidateQueries({ queryKey: keys.security.passkeys });
    void refresh();
  };

  let body;
  if (!available) body = <p className={shared.muted}>{window.isSecureContext ? t("security.passkeysUnsupported") : t("security.passkeysNeedHttps")}</p>;
  else if (list.error && !list.data) body = <ErrorState error={list.error} onRetry={() => void list.refetch()} />;
  else if (!list.data)
    body = (
      <Delayed>
        <SkeletonText lines={2} />
      </Delayed>
    );
  else
    body = (
      <>
        {list.data.length > 0 && (
          <ul className={s.list}>
            {list.data.map((k) => (
              <li key={k.id} className={s.item}>
                <Icon icon={KeyRound} size="lg" className={s.statusIcon} />
                <div className={s.statusText}>
                  <span className={s.statusName}>{k.name}</span>
                  <span className={shared.muted}>
                    {joinMeta([
                      t("security.worksOn", { host: k.host }),
                      t("security.added", { when: formatDate(k.createdAt) }),
                      k.lastUsedAt ? t("security.lastUsed", { when: formatDate(k.lastUsedAt) }) : t("security.neverUsed"),
                    ])}
                  </span>
                </div>
                <div className={s.itemActions}>
                  <Button size="sm" variant="ghost" icon={Pencil} onClick={() => setRenaming(k)}>
                    <SpokenLabel spoken={t("security.renameNamed", { name: k.name })}>{t("security.rename")}</SpokenLabel>
                  </Button>
                  <Button size="sm" variant="danger" icon={Trash2} onClick={() => setRemoving(k)}>
                    <SpokenLabel spoken={t("security.removeNamed", { name: k.name })}>{t("security.remove")}</SpokenLabel>
                  </Button>
                </div>
              </li>
            ))}
          </ul>
        )}
        <div className={s.actions}>
          <Button
            icon={KeyRound}
            onClick={() => {
              setName(browserName());
              setAdding(true);
            }}
          >
            {t("security.addPasskey")}
          </Button>
        </div>
      </>
    );

  return (
    <Section title={t("security.passkeys")} id="security-passkeys">
      <div id="setting-passkeys" className={s.stack}>
        <p className={shared.muted}>{t("security.passkeysHelp")}</p>
        {body}
      </div>
      <PasswordConfirmDialog
        open={adding}
        onOpenChange={setAdding}
        title={t("security.addPasskey")}
        description={t("security.addPasskeyBody")}
        confirmLabel={t("security.addPasskey")}
        onConfirm={add}
        describeError={(e) =>
          hasCode(e, "passkeys_unavailable")
            ? t("auth.passkeysUnavailable")
            : isApiError(e, 409)
              ? t("security.passkeyExists")
              : hasCode(e, "passkey_failed")
                ? t("security.passkeyFailed")
                : null
        }
      >
        <Field label={t("security.passkeyName")} helper={t("security.passkeyNameHelp")}>
          {(p) => <TextInput {...p} value={name} maxLength={64} onChange={(e) => setName(e.target.value)} autoFocus />}
        </Field>
      </PasswordConfirmDialog>
      <RenameDialog key={renaming?.id ?? "none"} passkey={renaming} onClose={() => setRenaming(null)} />
      <ConfirmDialog
        open={removing !== null}
        onOpenChange={(o) => {
          if (!o) {
            setRemoving(null);
            m.remove.reset();
          }
        }}
        title={t("security.removeTitle", { name: removing?.name ?? "" })}
        consequence={t("security.removeBody")}
        confirmLabel={t("security.removePasskey")}
        busy={m.remove.isPending}
        error={m.remove.error ? <FormError>{errorText(m.remove.error)}</FormError> : null}
        onConfirm={() =>
          removing &&
          settle(m.remove.mutateAsync(removing.id), () => {
            toast({ title: t("security.removed", { name: removing.name }) });
            setRemoving(null);
          })
        }
      />
    </Section>
  );
}

function RenameDialog({ passkey, onClose }: { passkey: Passkey | null; onClose: () => void }) {
  const { t } = useTranslation();
  const { rename } = usePasskeyMutations();
  const [name, setName] = useState(passkey?.name ?? "");
  const [error, setError] = useState<string | null>(null);
  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (!passkey) return;
    if (!name.trim()) return setError(t("security.nameRequired"));
    rename.mutate(
      { id: passkey.id, name: name.trim() },
      {
        onSuccess: () => onClose(),
        onError: (err) => setError(isApiError(err, 400) ? t("security.nameInvalid") : errorText(err)),
      },
    );
  };
  return (
    <Dialog open={passkey !== null} onOpenChange={(o) => !o && onClose()} title={t("security.renameTitle")}>
      <Form onSubmit={submit}>
        <Field label={t("security.passkeyName")} error={error}>
          {(p) => <TextInput {...p} value={name} maxLength={64} onChange={(e) => setName(e.target.value)} autoFocus />}
        </Field>
        <div className={s.actions}>
          <Button variant="ghost" onClick={onClose}>
            {t("common.cancel")}
          </Button>
          <Button type="submit" variant="primary" loading={rename.isPending}>
            {t("security.rename")}
          </Button>
        </div>
      </Form>
    </Dialog>
  );
}
