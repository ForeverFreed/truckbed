import { useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { isApiError } from "@/api/client";
import { useLogin } from "@/api/queries";
import { Button } from "@/components/Button";
import { Field, Form, FormError, TextInput } from "@/components/Field";
import { errorText } from "@/lib/errors";
import { usePageTitle } from "@/lib/pageTitle";
import s from "./Auth.module.css";

export function Login() {
  const { t } = useTranslation();
  usePageTitle(t("auth.signInTitle"));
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
        onError: (err) => {
          if (isApiError(err, 401)) setError(t("auth.wrongCredentials"));
          else if (isApiError(err, 429)) {
            const wait = Number(err.response?.headers.get("Retry-After"));
            setError(wait > 0 ? t("auth.tooManyAttemptsWait", { count: Math.max(1, Math.ceil(wait / 60)) }) : t("errors.rateLimited"));
          } else setError(errorText(err));
        },
      },
    );
  };

  return (
    <main className={s.page}>
      <div className={s.card}>
        <img src="/favicon.svg" alt="" className={s.logo} />
        <h1 className={s.title}>{t("auth.signInTitle")}</h1>
        <Form onSubmit={submit}>
          <Field label={t("auth.username")}>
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
        </Form>
      </div>
    </main>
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