import { KeyRound, LogOut, Server, Settings } from "lucide-react";
import { lazy, Suspense, useState } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import { useLogout } from "@/api/queries";
import { useUser } from "@/lib/session";
import { Icon } from "./Icon";
import { Menu, MenuItem, MenuLabel, MenuLinkItem, MenuSeparator } from "./Menu";
import s from "./ProfileMenu.module.css";

// Loaded on first use: keeps Radix Dialog out of the initial bundle (DESIGN.md §16).
const ChangePasswordDialog = lazy(() => import("./ChangePasswordDialog"));

/** Avatar initial for a user. */
export function Avatar({ name }: { name: string }) {
  return (
    <span className={s.avatar} aria-hidden="true">
      {name.charAt(0).toUpperCase()}
    </span>
  );
}

/** The account menu in the top bar (desktop/tablet). Phones use the Profile tab. */
export function ProfileMenu() {
  const { t } = useTranslation();
  const user = useUser();
  const name = user.displayName || user.username;
  const [changing, setChanging] = useState(false);
  const logout = useLogout();
  return (
    <>
      <Menu
        label={t("profile.menu")}
        trigger={
          <button type="button" className={s.trigger} aria-label={t("profile.menuFor", { name })}>
            <Avatar name={name} />
          </button>
        }
      >
        <MenuLabel>{name}</MenuLabel>
        <MenuLinkItem>
          <Link to="/settings">
            <span className={s.item}>
              <Icon icon={Settings} size="sm" />
              {t("nav.mySettings")}
            </span>
          </Link>
        </MenuLinkItem>
        {user.role === "admin" && (
          <MenuLinkItem>
            <Link to="/admin">
              <span className={s.item}>
                <Icon icon={Server} size="sm" />
                {t("nav.serverSettings")}
              </span>
            </Link>
          </MenuLinkItem>
        )}
        <MenuItem onSelect={() => setChanging(true)}>
          <span className={s.item}>
            <Icon icon={KeyRound} size="sm" />
            {t("profile.changePassword")}
          </span>
        </MenuItem>
        <MenuSeparator />
        <MenuItem onSelect={() => logout.mutate()}>
          <span className={s.item}>
            <Icon icon={LogOut} size="sm" />
            {t("profile.signOut")}
          </span>
        </MenuItem>
      </Menu>
      {changing && (
        <Suspense fallback={null}>
          <ChangePasswordDialog open onOpenChange={setChanging} />
        </Suspense>
      )}
    </>
  );
}
