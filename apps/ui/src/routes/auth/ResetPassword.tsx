import { useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { Link, useSearchParams } from "react-router";
import { useConfirmReset } from "@/api/account";
import { hasCode, isApiError } from "@/api/client";
import { Button } from "@/components/Button";
import { Field, Form, FormError, TextInput } from "@/components/Field";
import { errorText } from "@/lib/errors";
import s from "@/routes/Auth.module.css";
import { AuthPage } from "./AuthPage";
import "@/i18n/account";

/**
 * Set a new password from a reset link (`?token=`). The link works once, for an hour; every
 * device of the account is signed out afterwards.
 */
export default function ResetPassword() {
  const { t } = useTranslation();
  const [params] = useSearchParams();
  const token = params.get("token");
  const confirmReset = useConfirmReset();
  const [password, setPassword] = useState("");
  const [confirm, setConfirm] = useState("");
  const [errors, setErrors] = useState<{ password?: string; confirm?: string; form?: string }>({});
  const [done, setDone] = useState(false);
  const [invalid, setInvalid] = useState(!token);
  const back = (
    <Link to="/" className={s.link}>
      {t("auth.backToSignIn")}
    </Link>
  );

  if (done)
    return (
      <AuthPage title={t("reset.doneTitle")} lead={t("reset.doneBody")}>
        <Button asChild variant="primary" size="lg">
          <Link to="/">{t("auth.signIn")}</Link>
        </Button>
      </AuthPage>
    );
  if (invalid)
    return (
      <AuthPage title={t("links.invalidTitle")} lead={t("reset.invalidBody")}>
        <Button asChild variant="primary" size="lg">
          <Link to="/forgot-password">{t("reset.newLink")}</Link>
        </Button>
        {back}
      </AuthPage>
    );

  const submit = (e: FormEvent) => {
    e.preventDefault();
    const errs: typeof errors = {};
    if (password.length < 8) errs.password = t("auth.passwordTooShort");
    if (password !== confirm) errs.confirm = t("auth.passwordsDiffer");
    setErrors(errs);
    if (Object.keys(errs).length || !token) return;
    confirmReset.mutate(
      { token, newPassword: password },
      {
        onSuccess: () => setDone(true),
        onError: (err) => {
          if (hasCode(err, "link_invalid")) setInvalid(true);
          else if (isApiError(err, 400)) setErrors({ password: t("reset.rejected", { reason: err.message }) });
          else setErrors({ form: errorText(err) });
        },
      },
    );
  };

  return (
    <AuthPage title={t("reset.title")} lead={t("reset.lead")}>
      <Form onSubmit={submit}>
        <Field label={t("profile.newPassword")} helper={t("auth.passwordHelp")} error={errors.password}>
          {(p) => (
            <TextInput {...p} type="password" autoComplete="new-password" value={password} onChange={(e) => setPassword(e.target.value)} autoFocus />
          )}
        </Field>
        <Field label={t("profile.confirmPassword")} error={errors.confirm}>
          {(p) => <TextInput {...p} type="password" autoComplete="new-password" value={confirm} onChange={(e) => setConfirm(e.target.value)} />}
        </Field>
        <FormError>{errors.form}</FormError>
        <Button type="submit" variant="primary" size="lg" loading={confirmReset.isPending}>
          {t("reset.submit")}
        </Button>
      </Form>
      {back}
    </AuthPage>
  );
}
