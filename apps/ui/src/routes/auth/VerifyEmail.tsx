import { useQueryClient } from "@tanstack/react-query";
import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { Link, useNavigate, useSearchParams } from "react-router";
import { verifyEmail, type VerifyResult } from "@/api/account";
import { hasCode } from "@/api/client";
import { keys } from "@/api/keys";
import { signedIn } from "@/api/queries";
import { Button } from "@/components/Button";
import { Delayed, SkeletonText } from "@/components/Skeleton";
import { ErrorState } from "@/components/States";
import s from "@/routes/Auth.module.css";
import { AuthPage } from "./AuthPage";
import "@/i18n/account";

/**
 * Confirm an email address from its link (`?token=`): sent on sign-up, and when someone changes
 * their address (they may be signed in then). An account that was waiting for this signs in.
 */
export default function VerifyEmail({ signedInAlready = false }: { signedInAlready?: boolean }) {
  const { t } = useTranslation();
  const qc = useQueryClient();
  const navigate = useNavigate();
  const [params] = useSearchParams();
  const token = params.get("token");
  const [result, setResult] = useState<VerifyResult | null>(null);
  const [error, setError] = useState<unknown>(null);
  const [attempt, setAttempt] = useState(0);

  useEffect(() => {
    if (!token) return;
    let active = true;
    // `verifyEmail` sends each token once per page load, whatever StrictMode does here.
    verifyEmail(token, (user) => signedIn(qc, user)).then(
      (r) => {
        if (!active) return;
        setResult(r);
        if (r === "signedIn") void navigate("/", { replace: true });
        // The account has a new address. Signed out there is nothing to refresh, and `App` takes
        // the signed-out pages away while it asks who is signed in: this one would come back,
        // confirm from memory and ask again, without end.
        else if (signedInAlready) void qc.invalidateQueries({ queryKey: keys.me });
      },
      (e: unknown) => active && setError(e),
    );
    return () => {
      active = false;
    };
  }, [token, qc, navigate, attempt, signedInAlready]);

  const home = signedInAlready ? "/settings/profile" : "/";
  if (!token || hasCode(error, "link_invalid"))
    return (
      <AuthPage title={t("links.invalidTitle")} lead={t("verify.invalidBody")}>
        <Link to={home} className={s.link}>
          {signedInAlready ? t("verify.toProfile") : t("auth.backToSignIn")}
        </Link>
      </AuthPage>
    );
  if (error)
    return (
      <AuthPage title={t("verify.title")}>
        <ErrorState
          error={error}
          onRetry={() => {
            setError(null);
            setAttempt((a) => a + 1);
          }}
        />
      </AuthPage>
    );
  if (result === "confirmed")
    return (
      <AuthPage title={t("verify.doneTitle")} lead={signedInAlready ? t("verify.doneBodySignedIn") : t("verify.doneBody")}>
        <Button asChild variant="primary" size="lg">
          <Link to={home}>{signedInAlready ? t("verify.toProfile") : t("auth.signIn")}</Link>
        </Button>
      </AuthPage>
    );
  return (
    <AuthPage title={t("verify.title")} lead={t("verify.working")}>
      <Delayed>
        <SkeletonText lines={2} />
      </Delayed>
    </AuthPage>
  );
}
