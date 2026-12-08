import { useQueryClient } from "@tanstack/react-query";
import { KeyRound } from "lucide-react";
import { useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import { hasCode, isApiError } from "@/api/client";
import { signedIn, useAuthOptions, useLogin, useMfaLogin, type MfaChallenge } from "@/api/queries";
import { Button } from "@/components/Button";
import { Field, Form, FormError, TextInput } from "@/components/Field";
import { Notice } from "@/components/Notice";
import { ServerBrand } from "@/components/ServerMark";
import { cx } from "@/lib/cx";
import { errorText, tooManyText } from "@/lib/errors";
import { usePageTitle } from "@/lib/pageTitle";
import { useMediaQuery } from "@/lib/useMediaQuery";
import shared from "@/styles/shared.module.css";
import s from "./Auth.module.css";

/**
 * Sign in (DESIGN.md §11, signed-out pages): username or email and password, then a second
 * step when the account has one (authenticator code, recovery code or passkey). Also the way to
 * the other signed-out pages: forgot password, create account, sign in with a passkey, and
 * "Sign in with a code" (quick connect), which comes first on TVs. Kept small: every signed-out
 * device loads it, TVs included; the passkey code loads only when a passkey button is pressed.
 */
export function Login() {
  const { t } = useTranslation();
  const options = useAuthOptions().data;
  const [challenge, setChallenge] = useState<MfaChallenge | null>(null);
  const [message, setMessage] = useState<string | null>(null);
  const [passkeyError, setPasskeyError] = useState<string | null>(null);
  const tv = useTvLayout();
  usePageTitle(t("auth.signInTitle"));

  const quickConnect = options?.quickConnect && (
    <Button asChild variant="secondary" size="lg">
      <Link to="/quick-connect">{t("auth.withCode")}</Link>
    </Button>
  );

  return (
    <main className={s.page}>
      <div className={s.card}>
        <ServerBrand />
        <h1 className={s.title}>{challenge ? t("auth.secondStepTitle") : t("auth.signInTitle")}</h1>
        {tv && !challenge && quickConnect && (
          // 10-foot: typing a password with a remote is slow, so the code comes first (§12.4).
          <div className={s.alternatives}>
            <p className={s.lead}>{t("auth.withCodeLead")}</p>
            {quickConnect}
            <p className={s.divider}>{t("auth.or")}</p>
          </div>
        )}
        {challenge ? (
          <SecondStep
            challenge={challenge}
            onRestart={(why) => {
              setChallenge(null);
              setMessage(why);
            }}
          />
        ) : (
          <PasswordStep message={message} onChallenge={setChallenge} />
        )}
        {!challenge && (
          <div className={s.alternatives}>
            {webauthnAvailable() && <PasskeyButton mfaToken={null} label={t("auth.withPasskey")} onMessage={setPasskeyError} />}
            <FormError>{passkeyError}</FormError>
            {!tv && quickConnect}
            {options?.openSignup && (
              <p className={shared.muted}>
                {t("auth.newHere")}{" "}
                <Link to="/signup" className={cx(s.link, s.inlineLink)}>
                  {t("auth.createAccount")}
                </Link>
              </p>
            )}
          </div>
        )}
      </div>
    </main>
  );
}

/** Passkeys work here: WebAuthn exists and the page is a secure context (HTTPS or localhost). */
function webauthnAvailable(): boolean {
  return typeof window.PublicKeyCredential === "function" && window.isSecureContext;
}

/**
 * The 10-foot layout (DESIGN.md §12.4): "Sign in with a code" comes first. TV mode sets
 * `data-tv` on <html>; very wide screens get the same layout.
 */
function useTvLayout(): boolean {
  const wide = useMediaQuery("(min-width: 1600px)");
  return wide || document.documentElement.hasAttribute("data-tv");
}

function PasswordStep({ message, onChallenge }: { message: string | null; onChallenge: (c: MfaChallenge) => void }) {
  const { t } = useTranslation();
  const options = useAuthOptions().data;
  const [username, setUsername] = useState("");
  const [password, setPassword] = useState("");
  const [error, setError] = useState<string | null>(null);
  const login = useLogin();

  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (!username.trim() || !password) {
      setError(t("auth.missingCredentials"));
      return;
    }
    setError(null);
    login.mutate(
      { username: username.trim(), password, deviceName: browserName() },
      {
        onSuccess: (res) => {
          if (res.kind === "mfa") onChallenge(res.challenge);
        },
        onError: (err) => {
          if (isApiError(err, 401)) setError(t("auth.wrongCredentials"));
          else if (hasCode(err, "email_not_verified")) setError(t("auth.emailNotVerified"));
          else setError(tooManyText(err) ?? errorText(err));
        },
      },
    );
  };

  return (
    <Form onSubmit={submit}>
      {message && !error && (
        <Notice role="status">{message}</Notice>
      )}
      <Field label={t("auth.usernameOrEmail")}>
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
      <Field label={t("auth.password")}>
        {(p) => <TextInput {...p} type="password" autoComplete="current-password" value={password} onChange={(e) => setPassword(e.target.value)} />}
      </Field>
      <FormError>{error}</FormError>
      <Button type="submit" variant="primary" size="lg" loading={login.isPending}>
        {t("auth.signIn")}
      </Button>
      {options?.passwordReset && (
        <Link to="/forgot-password" className={s.link}>
          {t("auth.forgotPassword")}
        </Link>
      )}
    </Form>
  );
}

/** The second step: an authenticator code (or a recovery code instead), or a passkey. */
function SecondStep({ challenge, onRestart }: { challenge: MfaChallenge; onRestart: (why: string | null) => void }) {
  const { t } = useTranslation();
  const hasTotp = challenge.methods.includes("totp");
  const passkey = challenge.methods.includes("passkey") && webauthnAvailable();
  const [recovery, setRecovery] = useState(false);
  const [code, setCode] = useState("");
  const [error, setError] = useState<string | null>(null);
  const mfa = useMfaLogin();

  const submit = (e: FormEvent) => {
    e.preventDefault();
    const value = recovery ? code.trim() : code.replace(/\s/g, "");
    if (!recovery && !/^\d{6}$/.test(value)) return setError(t("auth.codeFormat"));
    if (recovery && !value) return setError(t("auth.recoveryRequired"));
    setError(null);
    mfa.mutate(
      { mfaToken: challenge.mfaToken, code: value },
      {
        onError: (err) => {
          if (hasCode(err, "mfa_expired")) onRestart(t("auth.mfaExpired"));
          else if (hasCode(err, "invalid_code")) setError(recovery ? t("auth.recoveryWrong") : t("auth.codeWrong"));
          else setError(tooManyText(err) ?? errorText(err));
        },
      },
    );
  };

  return (
    <>
      {hasTotp && (
        <Form onSubmit={submit}>
          <p className={s.lead}>{recovery ? t("auth.recoveryLead") : t("auth.codeLead")}</p>
          <Field label={recovery ? t("auth.recoveryCode") : t("auth.code")} error={error}>
            {(p) =>
              recovery ? (
                <TextInput
                  {...p}
                  key="recovery"
                  mono
                  autoComplete="off"
                  autoCapitalize="none"
                  spellCheck={false}
                  value={code}
                  onChange={(e) => setCode(e.target.value)}
                  autoFocus
                />
              ) : (
                <TextInput
                  {...p}
                  key="code"
                  mono
                  inputMode="numeric"
                  autoComplete="one-time-code"
                  maxLength={7}
                  value={code}
                  onChange={(e) => setCode(e.target.value)}
                  autoFocus
                />
              )
            }
          </Field>
          <Button type="submit" variant="primary" size="lg" loading={mfa.isPending}>
            {t("auth.verify")}
          </Button>
          <button
            type="button"
            className={s.linkButton}
            onClick={() => {
              setRecovery(!recovery);
              setCode("");
              setError(null);
            }}
          >
            {recovery ? t("auth.useApp") : t("auth.useRecovery")}
          </button>
        </Form>
      )}
      {passkey && (
        <div className={s.alternatives}>
          {!hasTotp && <p className={s.lead}>{t("auth.passkeyLead")}</p>}
          <PasskeyButton
            mfaToken={challenge.mfaToken}
            label={t("auth.usePasskey")}
            primary={!hasTotp}
            onMessage={(why, restart) => (restart ? onRestart(why) : setError(why))}
          />
          {!hasTotp && <FormError>{error}</FormError>}
        </div>
      )}
      {!hasTotp && !passkey && <FormError>{t("auth.passkeyNeeded")}</FormError>}
      <button type="button" className={s.linkButton} onClick={() => onRestart(null)}>
        {t("auth.startOver")}
      </button>
    </>
  );
}

/**
 * Sign in with a passkey: on its own (the browser offers this server's passkeys, no username)
 * or as the second step. The WebAuthn helper loads only now. Cancelling the browser's prompt
 * just returns to the form.
 */
function PasskeyButton({
  mfaToken,
  label,
  primary,
  onMessage,
}: {
  mfaToken: string | null;
  label: string;
  primary?: boolean;
  onMessage: (message: string | null, restart?: boolean) => void;
}) {
  const { t } = useTranslation();
  const qc = useQueryClient();
  const [busy, setBusy] = useState(false);
  const run = async () => {
    setBusy(true);
    onMessage(null);
    try {
      const [{ getPasskey, PasskeyCancelled }, account] = await Promise.all([import("@/lib/webauthn"), import("@/api/account")]);
      const { ceremony, options } = await account.startPasskeySignIn(mfaToken);
      let credential: Record<string, unknown>;
      try {
        credential = await getPasskey(options);
      } catch (e) {
        if (e instanceof PasskeyCancelled) return;
        throw e;
      }
      const res = await account.finishPasskeySignIn(ceremony, credential, browserName());
      signedIn(qc, res.user);
    } catch (e) {
      if (hasCode(e, "mfa_expired")) onMessage(t("auth.mfaExpired"), true);
      else if (hasCode(e, "passkeys_unavailable")) onMessage(t("auth.passkeysUnavailable"));
      else if (hasCode(e, "no_passkeys")) onMessage(t("auth.noPasskeysHere"));
      else if (hasCode(e, "passkey_failed")) onMessage(t("auth.passkeyFailed"));
      else onMessage(tooManyText(e) ?? errorText(e));
    } finally {
      setBusy(false);
    }
  };
  return (
    <Button variant={primary ? "primary" : "secondary"} size="lg" icon={KeyRound} loading={busy} onClick={() => void run()}>
      {label}
    </Button>
  );
}

/** A readable device name for the session list, e.g. "Chrome on Linux". */
export function browserName(): string {
  const ua = navigator.userAgent;
  const browser = /Edg\//.test(ua)
    ? "Edge"
    : /Firefox\//.test(ua)
      ? "Firefox"
      : /Chrome\//.test(ua)
        ? "Chrome"
        : /Safari\//.test(ua)
          ? "Safari"
          : "Browser";
  const os = /Windows/.test(ua)
    ? "Windows"
    : /Android/.test(ua)
      ? "Android"
      : /iPhone|iPad/.test(ua)
        ? "iOS"
        : /Mac OS/.test(ua)
          ? "macOS"
          : /Web0S|webOS/.test(ua)
            ? "webOS"
            : /Tizen/.test(ua)
              ? "Tizen"
              : /Linux/.test(ua)
                ? "Linux"
                : "";
  return os ? `${browser} on ${os}` : browser;
}
