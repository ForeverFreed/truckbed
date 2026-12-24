import type { ComponentProps } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import { useServerReachable } from "@/api/connection";
import { cx } from "@/lib/cx";
import s from "./PlayLink.module.css";

/** Why nothing can be played right now, or `undefined`: the server can't be reached (DESIGN.md §9). */
export function usePlayOff(): string | undefined {
  const { t } = useTranslation();
  return useServerReachable() ? undefined : t("states.playOff");
}

/**
 * A link that starts playback. While the server can't be reached it is disabled and its title says
 * why. It stays the same focusable element, so focus isn't lost when the server goes or comes back.
 */
export function PlayLink({ className, title, onClick, ...props }: ComponentProps<typeof Link>) {
  const off = usePlayOff();
  return (
    <Link
      {...props}
      className={cx(className, off && s.off)}
      title={off ?? title}
      aria-disabled={off ? true : undefined}
      onClick={(e) => {
        if (off) e.preventDefault();
        else onClick?.(e);
      }}
    />
  );
}
