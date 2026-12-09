import { Mail } from "lucide-react";
import { useId, useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { useTestEmail } from "@/api/account";
import { hasCode, isApiError } from "@/api/client";
import { Button } from "./Button";
import { Dialog } from "./Dialog";
import { Field, Form, FormError, TextInput } from "./Field";
import { errorText } from "@/lib/errors";
import { useUser } from "@/lib/session";
import shared from "@/styles/shared.module.css";
import "@/i18n/admin";

/**
 * "Send test email" beside the Email settings (Server → Users): sends one with the saved
 * settings, to you or an address you enter, and shows the mail server's answer when it fails.
 */
export function TestEmailButton() {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  return (
    <>
      <Button size="sm" icon={Mail} onClick={() => setOpen(true)}>
        {t("admin.email.test")}
      </Button>
      {open && <TestEmailDialog onClose={() => setOpen(false)} />}
    </>
  );
}

function TestEmailDialog({ onClose }: { onClose: () => void }) {
  const { t } = useTranslation();
  const formId = useId();
  const me = useUser();
  const send = useTestEmail();
  const [to, setTo] = useState("");
  const [sentTo, setSentTo] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const submit = (e: FormEvent) => {
    e.preventDefault();
    setError(null);
    setSentTo(null);
    const address = to.trim() || null;
    send.mutate(address, {
      onSuccess: () => setSentTo(address ?? me.email ?? ""),
      onError: (err) =>
        setError(
          hasCode(err, "email_not_configured")
            ? t("admin.email.notConfigured")
            : hasCode(err, "email_failed")
              ? t("admin.email.failed", { reason: err.message })
              : isApiError(err, 400)
                ? t("admin.email.badAddress", { reason: err.message })
                : errorText(err),
        ),
    });
  };
  return (
    <Dialog
      open
      onOpenChange={(o) => !o && onClose()}
      title={t("admin.email.testTitle")}
      description={t("admin.email.testBody")}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            {t("common.close")}
          </Button>
          <Button type="submit" form={formId} variant="primary" loading={send.isPending}>
            {t("admin.email.send")}
          </Button>
        </>
      }
    >
      <Form id={formId} onSubmit={submit}>
        <Field
          label={t("admin.email.sendTo")}
          optional={t("common.optional")}
          helper={me.email ? t("admin.email.sendToHelp", { email: me.email }) : t("admin.email.sendToHelpNoEmail")}
        >
          {(p) => (
            <TextInput {...p} type="email" autoComplete="email" autoCapitalize="none" spellCheck={false} value={to} onChange={(e) => setTo(e.target.value)} autoFocus />
          )}
        </Field>
        <FormError>{error}</FormError>
        <p className={shared.mutedSmall} role="status">
          {sentTo !== null ? t("admin.email.sent", { email: sentTo }) : ""}
        </p>
      </Form>
    </Dialog>
  );
}
