import { useId, useState, type FormEvent, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { hasCode } from "@/api/client";
import { errorText, tooManyText } from "@/lib/errors";
import { Button } from "./Button";
import { Dialog } from "./Dialog";
import { Field, Form, FormError, TextInput } from "./Field";
import "@/i18n/account";

/**
 * Asks for your current password before a change to how you sign in (DESIGN.md §11, Security):
 * setting up or turning off an authenticator app, new recovery codes, adding or removing a passkey.
 * `onConfirm` gets the password and throws the server's error; a wrong password stays here with
 * the input kept. `describeError` turns other failures into words (else the generic text).
 * `children` adds fields above the password (a passkey's name).
 */
export function PasswordConfirmDialog({
  open,
  onOpenChange,
  title,
  description,
  confirmLabel,
  danger,
  onConfirm,
  describeError,
  children,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  title: string;
  description: ReactNode;
  confirmLabel: string;
  danger?: boolean;
  /** Resolves when done (the dialog closes), or `false` to stay open quietly (a canceled prompt). */
  onConfirm: (password: string) => Promise<void | false>;
  describeError?: (e: unknown) => string | null;
  children?: ReactNode;
}) {
  const { t } = useTranslation();
  const formId = useId();
  const [password, setPassword] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [formError, setFormError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const close = (o: boolean) => {
    if (!o) {
      setPassword("");
      setError(null);
      setFormError(null);
    }
    onOpenChange(o);
  };

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if (busy) return;
    if (!password) return setError(t("security.passwordRequired"));
    setError(null);
    setFormError(null);
    setBusy(true);
    try {
      const result = await onConfirm(password);
      if (result !== false) close(false);
    } catch (err) {
      if (hasCode(err, "wrong_password")) setError(t("security.passwordWrong"));
      else setFormError(tooManyText(err) ?? describeError?.(err) ?? errorText(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Dialog
      open={open}
      onOpenChange={close}
      title={title}
      description={description}
      footer={
        <>
          <Button variant="ghost" onClick={() => close(false)}>
            {t("common.cancel")}
          </Button>
          <Button type="submit" form={formId} variant={danger ? "dangerSolid" : "primary"} loading={busy}>
            {confirmLabel}
          </Button>
        </>
      }
    >
      <Form id={formId} onSubmit={(e) => void submit(e)}>
        {children}
        <Field label={t("security.currentPassword")} error={error}>
          {(p) => (
            <TextInput
              {...p}
              type="password"
              autoComplete="current-password"
              value={password}
              onChange={(e) => setPassword(e.target.value)}
              autoFocus={!children}
            />
          )}
        </Field>
        <FormError>{formError}</FormError>
      </Form>
    </Dialog>
  );
}
