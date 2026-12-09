import type { User } from "@truckbed/api-client";
import { LogOut } from "lucide-react";
import { useTranslation } from "react-i18next";
import { useLogout } from "@/api/queries";
import { Button } from "@/components/Button";
import { ServerBrand } from "@/components/ServerMark";
import { cx } from "@/lib/cx";
import { UserContext } from "@/lib/session";
import { webauthnAvailable } from "@/lib/webauthn";
import a from "@/routes/Auth.module.css";
import { usePageTitle } from "@/lib/pageTitle";
import { AuthenticatorSection, PasskeySection } from "./Security";
import s from "./Security.module.css";
import "@/i18n/account";

/**
 * The server requires a second sign-in step this user hasn't set up (DESIGN.md §11): nothing
 * else works until they have (the server answers 403 `mfa_setup_required`), so this replaces
 * the app. Once an authenticator app (after its recovery codes) or a passkey is added, `me`
 * is refetched and the app opens the page that was asked for.
 */
export default function ForcedSetup({ user }: { user: User }) {
  const { t } = useTranslation();
  const logout = useLogout();
  usePageTitle(t("security.forcedTitle"));
  return (
    <UserContext.Provider value={user}>
      <main className={a.page}>
        <div className={cx(a.card, a.wide)}>
          <ServerBrand />
          <h1 className={a.title}>{t("security.forcedTitle")}</h1>
          <p className={a.lead}>{t("security.forcedLead")}</p>
          <div className={s.stack}>
            <AuthenticatorSection forced />
            {webauthnAvailable() && <PasskeySection />}
          </div>
          <div>
            <Button variant="danger" icon={LogOut} onClick={() => logout.mutate()} loading={logout.isPending}>
              {t("profile.signOut")}
            </Button>
          </div>
        </div>
      </main>
    </UserContext.Provider>
  );
}
