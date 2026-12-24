import { useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { Link, useSearchParams } from "react-router";
import { useInviteInfo, useSignup } from "@/api/account";
import { hasCode, isApiError } from "@/api/client";
import { useAuthOptions } from "@/api/queries";
import { Button } from "@/components/Button";
import { Field, FieldRow, Form, FormError, TextInput } from "@/components/Field";
import { Delayed, SkeletonText } from "@/components/Skeleton";
import { ErrorState } from "@/components/States";
import { usernameError } from "@/lib/accountFields";
import { browserName } from "@/lib/browserName";
import { cx } from "@/lib/cx";
import { errorText, tooManyText } from "@/lib/errors";
import s from "@/routes/Auth.module.css";
import shared from "@/styles/shared.module.css";
import { AuthPage } from "./AuthPage";
import "@/i18n/account";

/**
 * Create an account (DESIGN.md §11.1): with an invite link (`?invite=`), or by
 * anyone when the server has open sign-up. Signs in at once, or asks to confirm the email
 * address first when the server requires it.
 */
export default function Signup() {
  const { t } = useTranslation();
  const [params] = useSearchParams();
  const token = params.get("invite");
  const options = useAuthOptions();
  const invite = useInviteInfo(token);
  const [pending, setPending] = useState<{ email: string; sent: boolean } | null>(null);
  const [closed, setClosed] = useState(false);
  const [badInvite, setBadInvite] = useState(false);
  const back = (
    <Link to="/" className={s.link}>
      {t("auth.backToSignIn")}
    </Link>
  );

  if (pending)
    return (
      <AuthPage
        title={pending.sent ? t("signup.checkEmailTitle") : t("signup.emailFailedTitle")}
        lead={t(pending.sent ? "signup.checkEmailBody" : "signup.emailFailedBody", { email: pending.email })}
      >
        {back}
      </AuthPage>
    );
  if ((token && invite.error && hasCode(invite.error, "invite_invalid")) || badInvite)
    return (
      <AuthPage title={t("signup.inviteInvalidTitle")} lead={t("signup.inviteInvalidBody")}>
        {back}
      </AuthPage>
    );
  const source = token ? invite : options;
  // Only without an answer: a refetch that fails must not take the form away from someone typing.
  if (source.error && !source.data)
    return (
      <AuthPage title={t("signup.title")}>
        <ErrorState error={source.error} onRetry={() => void source.refetch()} />
        {back}
      </AuthPage>
    );
  if (!source.data)
    return (
      <AuthPage title={t("signup.title")}>
        <Delayed>
          <SkeletonText lines={5} />
        </Delayed>
      </AuthPage>
    );
  if ((!token && !options.data?.openSignup) || closed)
    return (
      <AuthPage title={t("signup.closedTitle")} lead={t("signup.closedBody")}>
        {back}
      </AuthPage>
    );

  return (
    <AuthPage title={t("signup.title")} lead={invite.data ? t("signup.invitedTo", { server: invite.data.serverName }) : undefined} wide>
      <SignupForm
        token={token}
        prefillEmail={invite.data?.email ?? ""}
        emailRequired={Boolean(options.data?.verifyEmail)}
        onCheckEmail={(email, sent) => setPending({ email, sent })}
        onClosed={() => setClosed(true)}
        onBadInvite={() => setBadInvite(true)}
      />
      <p className={shared.muted}>
        {t("signup.haveAccount")}{" "}
        <Link to="/" className={cx(s.link, s.inlineLink)}>
          {t("auth.signIn")}
        </Link>
      </p>
    </AuthPage>
  );
}

type Errors = { username?: string; email?: string; password?: string; confirm?: string; form?: string };

function SignupForm({
  token,
  prefillEmail,
  emailRequired,
  onCheckEmail,
  onClosed,
  onBadInvite,
}: {
  token: string | null;
  prefillEmail: string;
  emailRequired: boolean;
  onCheckEmail: (email: string, sent: boolean) => void;
  onClosed: () => void;
  onBadInvite: () => void;
}) {
  const { t } = useTranslation();
  const signup = useSignup();
  const [username, setUsername] = useState("");
  const [displayName, setDisplayName] = useState("");
  const [email, setEmail] = useState(prefillEmail);
  const [password, setPassword] = useState("");
  const [confirm, setConfirm] = useState("");
  const [errors, setErrors] = useState<Errors>({});

  const submit = (e: FormEvent) => {
    e.preventDefault();
    const errs: Errors = {};
    const badUsername = usernameError(username.trim());
    if (badUsername) errs.username = badUsername;
    if (emailRequired && !email.trim()) errs.email = t("signup.emailRequired");
    else if (email.trim() && !/^[^\s@]+@[^\s@]+$/.test(email.trim())) errs.email = t("signup.emailInvalid");
    if (password.length < 8) errs.password = t("auth.passwordTooShort");
    if (password !== confirm) errs.confirm = t("auth.passwordsDiffer");
    setErrors(errs);
    if (Object.keys(errs).length) return;
    signup.mutate(
      {
        username: username.trim(),
        password,
        displayName: displayName.trim() || null,
        email: email.trim() || null,
        inviteToken: token,
        deviceName: browserName(),
      },
      {
        onSuccess: (res) => {
          if (res.kind === "checkEmail") onCheckEmail(res.email, res.sent);
        },
        onError: (err) => {
          if (hasCode(err, "signup_closed")) onClosed();
          else if (hasCode(err, "invite_invalid")) onBadInvite();
          else if (isApiError(err, 409)) setErrors({ form: t("signup.taken") });
          else if (isApiError(err, 400)) setErrors({ form: t("signup.rejected", { reason: err.message }) });
          else setErrors({ form: tooManyText(err) ?? errorText(err) });
        },
      },
    );
  };

  return (
    <Form onSubmit={submit}>
      <FieldRow>
        <Field label={t("auth.username")} helper={t("auth.usernameRule")} error={errors.username}>
          {(p) => (
            <TextInput
              {...p}
              autoComplete="username"
              autoCapitalize="none"
              spellCheck={false}
              value={username}
              onChange={(e) => setUsername(e.target.value)}
              autoFocus
            />
          )}
        </Field>
        <Field label={t("setup.displayName")} optional={t("common.optional")}>
          {(p) => <TextInput {...p} autoComplete="name" value={displayName} onChange={(e) => setDisplayName(e.target.value)} />}
        </Field>
      </FieldRow>
      <Field
        label={t("signup.email")}
        optional={emailRequired ? undefined : t("common.optional")}
        helper={emailRequired ? t("signup.emailHelpRequired") : t("signup.emailHelp")}
        error={errors.email}
      >
        {(p) => (
          <TextInput
            {...p}
            type="email"
            autoComplete="email"
            autoCapitalize="none"
            spellCheck={false}
            value={email}
            onChange={(e) => setEmail(e.target.value)}
          />
        )}
      </Field>
      <FieldRow>
        <Field label={t("auth.password")} helper={t("auth.passwordHelp")} error={errors.password}>
          {(p) => <TextInput {...p} type="password" autoComplete="new-password" value={password} onChange={(e) => setPassword(e.target.value)} />}
        </Field>
        <Field label={t("profile.confirmPassword")} error={errors.confirm}>
          {(p) => <TextInput {...p} type="password" autoComplete="new-password" value={confirm} onChange={(e) => setConfirm(e.target.value)} />}
        </Field>
      </FieldRow>
      <FormError>{errors.form}</FormError>
      <Button type="submit" variant="primary" size="lg" loading={signup.isPending}>
        {t("auth.createAccount")}
      </Button>
    </Form>
  );
}
