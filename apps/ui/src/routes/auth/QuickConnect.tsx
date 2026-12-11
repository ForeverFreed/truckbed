import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import { pollQuickConnect, startQuickConnect } from "@/api/account";
import { hasCode } from "@/api/client";
import { keys } from "@/api/keys";
import { signedIn } from "@/api/queries";
import { Button } from "@/components/Button";
import { FormError } from "@/components/Field";
import { browserName } from "@/lib/browserName";
import { errorText, tooManyText } from "@/lib/errors";
import s from "@/routes/Auth.module.css";
import shared from "@/styles/shared.module.css";
import { AuthPage } from "./AuthPage";
import "@/i18n/account";

const POLL_MS = 2000;

/**
 * Sign in with a code (quick connect, DESIGN.md §11.1): this device shows a code; someone signed
 * in approves it under My settings → Devices, and this device signs in on its next check. Made
 * for TVs, where typing a password with a remote is slow.
 */
export default function QuickConnect() {
  const { t } = useTranslation();
  const qc = useQueryClient();
  const [attempt, setAttempt] = useState(0);
  const [expired, setExpired] = useState(false);
  const [pollError, setPollError] = useState<unknown>(null);
  // A query, not an effect: StrictMode's double mount must not ask for two codes.
  const code = useQuery({
    queryKey: keys.auth.quickConnect(attempt),
    queryFn: () => startQuickConnect(browserName()),
    staleTime: Infinity,
    gcTime: 0,
    retry: false,
    refetchOnWindowFocus: false,
  });
  const secret = code.data?.secret;

  // Ask every 2 s whether the code was approved, only while the page is visible.
  useEffect(() => {
    if (!secret || expired) return;
    const abort = new AbortController();
    let timer = 0;
    const tick = async () => {
      if (document.hidden) return;
      try {
        const user = await pollQuickConnect(secret, abort.signal);
        if (user) {
          signedIn(qc, user);
          return;
        }
        setPollError(null);
      } catch (e) {
        if (abort.signal.aborted) return;
        if (hasCode(e, "quick_connect_expired")) {
          setExpired(true);
          return;
        }
        setPollError(e);
      }
      if (!abort.signal.aborted) timer = window.setTimeout(() => void tick(), POLL_MS);
    };
    const onVisible = () => {
      if (document.hidden) return;
      window.clearTimeout(timer);
      void tick();
    };
    timer = window.setTimeout(() => void tick(), POLL_MS);
    document.addEventListener("visibilitychange", onVisible);
    return () => {
      abort.abort();
      window.clearTimeout(timer);
      document.removeEventListener("visibilitychange", onVisible);
    };
  }, [secret, expired, qc]);

  const again = () => {
    setExpired(false);
    setPollError(null);
    setAttempt((a) => a + 1);
  };
  const back = (
    <Link to="/" className={s.link}>
      {t("auth.backToSignIn")}
    </Link>
  );

  if (code.error) {
    const disabled = hasCode(code.error, "quick_connect_disabled");
    return (
      <AuthPage title={t("quickConnect.title")}>
        <FormError>{disabled ? t("quickConnect.disabled") : (tooManyText(code.error) ?? errorText(code.error))}</FormError>
        {!disabled && <Button onClick={again}>{t("common.retry")}</Button>}
        {back}
      </AuthPage>
    );
  }

  if (expired)
    return (
      <AuthPage title={t("quickConnect.expiredTitle")} lead={t("quickConnect.expiredBody")}>
        <Button variant="primary" size="lg" onClick={again} autoFocus>
          {t("quickConnect.newCode")}
        </Button>
        {back}
      </AuthPage>
    );

  const value = code.data?.code ?? "";
  return (
    <AuthPage title={t("quickConnect.title")} wide>
      <p className={s.lead}>{t("quickConnect.lead")}</p>
      <div className={s.codeBox} role="status" aria-live="polite">
        {value ? (
          <span className={s.code}>
            {/* Read letter by letter; shown in two groups of three. */}
            <span className="visually-hidden">{t("quickConnect.codeLabel", { code: value.split("").join(" ") })}</span>
            <span aria-hidden="true">{value.slice(0, 3)}</span>
            <span aria-hidden="true">{value.slice(3)}</span>
          </span>
        ) : (
          <span className={s.codePlaceholder} aria-hidden="true" />
        )}
      </div>
      <ol className={s.steps}>
        <li>{t("quickConnect.step1")}</li>
        <li>{t("quickConnect.step2")}</li>
        <li>{t("quickConnect.step3")}</li>
      </ol>
      <p className={shared.muted}>{t("quickConnect.waiting")}</p>
      {pollError ? <FormError>{errorText(pollError)}</FormError> : null}
      {back}
    </AuthPage>
  );
}
