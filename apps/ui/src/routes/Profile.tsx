import { FolderCog, KeyRound, LogOut, Settings, Users } from "lucide-react";
import { useState } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import { useLogout } from "@/api/queries";
import { Button } from "@/components/Button";
import { Icon } from "@/components/Icon";
import { Page, Section } from "@/components/Page";
import ChangePasswordDialog from "@/components/ChangePasswordDialog";
import { Avatar } from "@/components/ProfileMenu";
import { useUser } from "@/lib/session";
import s from "./Profile.module.css";

/**
 * Your account: the phone "Profile" tab, and where phone admins reach the server pages
 * (the sidebar's overflow, DESIGN.md §5.1).
 */
export default function Profile() {
  const { t } = useTranslation();
  const user = useUser();
  const name = user.displayName || user.username;
  const [changing, setChanging] = useState(false);
  const logout = useLogout();
  return (
    <Page title={t("nav.profile")}>
      <div className={s.who}>
        <Avatar name={name} />
        <div>
          <p className={s.name}>{name}</p>
          <p className={s.username}>{t("profile.handle", { username: user.username })}</p>
        </div>
      </div>
      <div className={s.actions}>
        <Button icon={KeyRound} onClick={() => setChanging(true)}>
          {t("profile.changePassword")}
        </Button>
        <Button icon={LogOut} variant="ghost" onClick={() => logout.mutate()} loading={logout.isPending}>
          {t("profile.signOut")}
        </Button>
      </div>
      {user.role === "admin" && (
        <Section title={t("nav.server")}>
          <ul className={s.links}>
            <li>
              <Link to="/admin/libraries" className={s.link}>
                <Icon icon={FolderCog} size="md" />
                {t("nav.adminLibraries")}
              </Link>
            </li>
            <li>
              <Link to="/admin/users" className={s.link}>
                <Icon icon={Users} size="md" />
                {t("nav.adminUsers")}
              </Link>
            </li>
            <li>
              <Link to="/admin/settings" className={s.link}>
                <Icon icon={Settings} size="md" />
                {t("nav.adminSettings")}
              </Link>
            </li>
          </ul>
        </Section>
      )}
      <ChangePasswordDialog open={changing} onOpenChange={setChanging} />
    </Page>
  );
}