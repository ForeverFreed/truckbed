import { useState, type FormEvent } from "react";
import { Trans, useTranslation } from "react-i18next";
import { isApiError } from "@/api/client";
import { useSetup } from "@/api/queries";
import { Button } from "@/components/Button";
import { Field, FieldRow, Form, FormError, TextInput } from "@/components/Field";
import { cx } from "@/lib/cx";
import { refusedField, usernameError } from "@/lib/accountFields";
import { refusalText } from "@/lib/errors";
import { usePageTitle } from "@/lib/pageTitle";
import s from "./Auth.module.css";

/** A shell command, not prose: the same in every language. */
const SETUP_TOKEN_COMMAND = "docker exec truckbed cat /config/setup-token";

/** First run: create the admin account, proving ownership with the setup token. */
export default function Setup({ onDone }: { onDone: () => void }) {
  const { t } = useTranslation();
  usePageTitle(t("setup.title"));
  const [token, setToken] = useState("");
  const [username, setUsername] = useState("");
  const [displayName, setDisplayName] = useState("");
  const [password, setPassword] = useState("");
  const [confirm, setConfirm] = useState("");
  const [errors, setErrors] = useState<{ token?: string; username?: string; password?: string; confirm?: string; form?: string }>({});
  const setup = useSetup();

  const submit = (e: FormEvent) => {
    e.preventDefault();
    const errs: typeof errors = {};
    if (!token.trim()) errs.token = t("setup.tokenRequired");
    const badUsername = usernameError(username.trim());
    if (badUsername) errs.username = badUsername;
    if (password.length < 8) errs.password = t("auth.passwordTooShort");
    if (password !== confirm) errs.confirm = t("auth.passwordsDiffer");
    setErrors(errs);
    if (Object.keys(errs).length) return;
    setup.mutate(
      { setupToken: token.trim(), username: username.trim(), password, displayName: displayName.trim() || null },
      {
        onSuccess: onDone,
        onError: (err) => {
          if (isApiError(err, 401) || isApiError(err, 403)) setErrors({ token: t("setup.tokenWrong") });
          else if (isApiError(err, 409)) setErrors({ form: t("setup.alreadySetUp") });
          else {
            const field = refusedField(err);
            setErrors({ [field === "username" || field === "password" ? field : "form"]: refusalText(err) });
          }
        },
      },
    );
  };

  return (
    <main className={s.page}>
      <div className={cx(s.card, s.wide)}>
        <img src="/logo.svg" width={158} height={107} alt="" className={s.logo} />
        <h1 className={s.title}>{t("setup.title")}</h1>
        <p className={s.lead}>{t("setup.lead")}</p>
        <Form onSubmit={submit}>
          <Field label={t("setup.token")} error={errors.token}>
            {(p) => (
              <TextInput
                {...p}
                mono
                autoComplete="off"
                autoCapitalize="none"
                spellCheck={false}
                value={token}
                onChange={(e) => setToken(e.target.value)}
                autoFocus
              />
            )}
          </Field>
          <div className={s.help}>
            <p>
              <Trans i18nKey="setup.tokenHelp" components={{ code: <code /> }} />
            </p>
            <pre>
              <code>{SETUP_TOKEN_COMMAND}</code>
            </pre>
          </div>
          <FieldRow>
            <Field label={t("auth.username")} helper={t("auth.usernameRule")} error={errors.username}>
              {(p) => (
                <TextInput {...p} autoComplete="username" autoCapitalize="none" spellCheck={false} value={username} onChange={(e) => setUsername(e.target.value)} />
              )}
            </Field>
            <Field label={t("setup.displayName")} optional={t("common.optional")}>
              {(p) => <TextInput {...p} autoComplete="name" value={displayName} onChange={(e) => setDisplayName(e.target.value)} />}
            </Field>
          </FieldRow>
          <FieldRow>
            <Field label={t("auth.password")} helper={t("auth.passwordHelp")} error={errors.password}>
              {(p) => <TextInput {...p} type="password" autoComplete="new-password" value={password} onChange={(e) => setPassword(e.target.value)} />}
            </Field>
            <Field label={t("profile.confirmPassword")} error={errors.confirm}>
              {(p) => <TextInput {...p} type="password" autoComplete="new-password" value={confirm} onChange={(e) => setConfirm(e.target.value)} />}
            </Field>
          </FieldRow>
          <FormError>{errors.form}</FormError>
          <Button type="submit" variant="primary" size="lg" loading={setup.isPending}>
            {t("setup.submit")}
          </Button>
        </Form>
      </div>
    </main>
  );
}