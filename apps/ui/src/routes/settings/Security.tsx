import { useTranslation } from "react-i18next";
import { Page } from "@/components/Page";
import { AuthenticatorSection, PasskeySection } from "@/components/SignInMethods";
import "@/i18n/account";

/** My settings → Security (DESIGN.md §11): two-step sign-in with an authenticator app, and passkeys. */
export default function SecurityPage() {
  const { t } = useTranslation();
  return (
    <Page title={t("security.title")}>
      <AuthenticatorSection />
      <PasskeySection />
    </Page>
  );
}
