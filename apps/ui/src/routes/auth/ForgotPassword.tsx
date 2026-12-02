import { useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import { useRequestReset } from "@/api/account";
import { hasCode } from "@/api/client";
import { Button } from "@/components/Button";
import { Field, Form, FormError, TextInput } from "@/components/Field";
import { errorText, tooManyText } from "@/lib/errors";
import s from "@/routes/Auth.module.css";
import { AuthPage } from "./AuthPage";
import "@/i18n/account";

/**
 * Forgot password (DESIGN.md §11, signed-out pages): asks for a reset link. The answer is the
 * same whether or not the account exists, so the page can't be used to find accounts.
 */
export default function ForgotPassword() {
  const { t } = useTranslation();
  const reset = useRequestReset();
  const [login, setLogin] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [sent, setSent] = useState(false);
  const back = (
    <Link to="/" className={s.link}>
      {t("auth.backToSignIn")}
    </Link>
  );

  if (sent)
    return (
      <AuthPage title={t("reset.sentTitle")} lead={t("reset.sentBody")}>
        {back}
      </AuthPage>
    );

  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (!login.trim()) return setError(t("reset.loginRequired"));
    setError(null);
    reset.mutate(login.trim(), {
      onSuccess: () => setSent(true),
      onError: (err) =>
        setError(hasCode(err, "password_reset_unavailable") ? t("reset.unavailable") : (tooManyText(err) ?? errorText(err))),
    });
  };

  return (
    <AuthPage title={t("reset.forgotTitle")} lead={t("reset.forgotLead")}>
      <Form onSubmit={submit}>
        <Field label={t("auth.usernameOrEmail")}>
          {(p) => (
            <TextInput
              {...p}
              autoComplete="username"
              autoCapitalize="none"
              spellCheck={false}
              value={login}
              onChange={(e) => setLogin(e.target.value)}
              autoFocus
            />
          )}
        </Field>
        <FormError>{error}</FormError>
        <Button type="submit" variant="primary" size="lg" loading={reset.isPending}>
          {t("reset.sendLink")}
        </Button>
      </Form>
      {back}
    </AuthPage>
  );
}
