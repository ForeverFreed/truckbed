import { Activity, ArrowLeftRight, LogOut, Server, Settings } from "lucide-react";
import { useState } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import { useLogout } from "@/api/queries";
import { cx } from "@/lib/cx";
import { useCan, useCanAny, useUser } from "@/lib/session";
import { platform } from "@/platform";
import shared from "@/styles/shared.module.css";
import { Icon } from "./Icon";
import { Menu, MenuItem, MenuLabel, MenuLinkItem, MenuSeparator } from "./Menu";
import s from "./ProfileMenu.module.css";

/**
 * A user's profile picture, or their initial without one (or while it fails to load).
 * Decorative: the name is always written next to it or in the control's label.
 */
export function Avatar({ name, src, size = "sm" }: { name: string; src?: string | null; size?: "sm" | "lg" }) {
  const [failed, setFailed] = useState<string | null>(null);
  const showImage = Boolean(src) && failed !== src;
  return (
    <span className={cx(s.avatar, size === "lg" && s.avatarLg)} aria-hidden="true">
      {showImage ? <img className={s.avatarImg} src={src ?? undefined} alt="" onError={() => setFailed(src ?? null)} /> : name.charAt(0).toUpperCase()}
    </span>
  );
}

/**
 * The account menu in the top bar (desktop/tablet): where My settings lives, the Server area
 * for a role that manages something, and Activity for one that manages users or libraries
 * (DESIGN.md §5.1), plus "Switch server" inside a shell that can pick another server. Phones
 * use the Profile tab.
 */
export function ProfileMenu() {
  const { t } = useTranslation();
  const user = useUser();
  const name = user.displayName || user.username;
  const logout = useLogout();
  const server = useCanAny();
  // Activity shows playbacks to `manage_users` and library work to `manage_libraries`.
  const users = useCan("manage_users");
  const activity = useCan("manage_libraries") || users;
  return (
    <Menu
      label={t("profile.menu")}
      trigger={
        <button type="button" className={cx(s.trigger, shared.fingertip)} aria-label={t("profile.menuFor", { name })}>
          <Avatar name={name} src={user.avatarUrl} />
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
      {server && (
        <MenuLinkItem>
          <Link to="/admin">
            <span className={s.item}>
              <Icon icon={Server} size="sm" />
              {t("nav.serverSettings")}
            </span>
          </Link>
        </MenuLinkItem>
      )}
      {activity && (
        <MenuLinkItem>
          <Link to="/admin/activity">
            <span className={s.item}>
              <Icon icon={Activity} size="sm" />
              {t("nav.activity")}
            </span>
          </Link>
        </MenuLinkItem>
      )}
      {platform.changeServer && (
        <MenuItem onSelect={platform.changeServer}>
          <span className={s.item}>
            <Icon icon={ArrowLeftRight} size="sm" />
            {t("profile.switchServer")}
          </span>
        </MenuItem>
      )}
      <MenuSeparator />
      <MenuItem onSelect={() => logout.mutate()}>
        <span className={s.item}>
          <Icon icon={LogOut} size="sm" />
          {t("profile.signOut")}
        </span>
      </MenuItem>
    </Menu>
  );
}
