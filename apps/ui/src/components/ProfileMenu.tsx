import { Activity, ArrowLeftRight, LogOut, Server, Settings } from "lucide-react";
import { memo } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import { useLogout } from "@/api/queries";
import { useCan, useCanAny, useUser } from "@/lib/session";
import { platform } from "@/platform";
import { Icon } from "./Icon";
import { Menu, MenuItem, MenuLabel, MenuLinkItem, MenuSeparator } from "./Menu";
import s from "./ProfileMenu.module.css";
import { Relay } from "./Relay";
import type { ControlProps } from "./Tooltip";

export { Avatar } from "./AccountButton";

/**
 * The account menu in the top bar (desktop/tablet): where My settings lives, the Server area
 * for a role that manages something, and Activity for one that manages users or libraries
 * (DESIGN.md §5.1), plus "Switch server" inside a shell that can pick another server. Phones
 * use the Profile tab. Loaded after first paint by `AccountButton`, which renders the button.
 *
 * `memo`: `onControl` renders `AccountButton` again, which must not lead back here.
 */
export const ProfileMenu = memo(function ProfileMenu({
  open,
  onOpenChange,
  onControl,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  onControl: (props: ControlProps) => void;
}) {
  const { t } = useTranslation();
  const user = useUser();
  const name = user.displayName || user.username;
  const logout = useLogout();
  const server = useCanAny();
  // Activity shows playbacks to `manage_users` and library work to `manage_libraries`.
  const users = useCan("manage_users");
  const activity = useCan("manage_libraries") || users;
  return (
    <Menu label={t("profile.menu")} open={open} onOpenChange={onOpenChange} trigger={<Relay onControl={onControl} />}>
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
});
