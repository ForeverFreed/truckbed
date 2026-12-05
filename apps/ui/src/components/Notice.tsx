import type { LucideIcon } from "lucide-react";
import type { ComponentProps, ReactNode } from "react";
import { cx } from "@/lib/cx";
import { Icon } from "./Icon";
import s from "./Notice.module.css";

/**
 * A neutral note on a raised panel: a message above a form or a hint on an empty page. With an
 * `icon` it tells a state of the server (`tone` colours the icon) and can offer the `action`
 * that settles it, which wraps below the text on narrow screens. Pass `role="status"` when it
 * appears on its own.
 */
export function Notice({
  icon,
  tone = "warning",
  action,
  className,
  children,
  ...rest
}: ComponentProps<"div"> & { icon?: LucideIcon; tone?: "warning" | "info"; action?: ReactNode }) {
  if (!icon)
    return (
      <div className={cx(s.notice, className)} {...rest}>
        {children}
      </div>
    );
  return (
    <div className={cx(s.notice, s.split, className)} {...rest}>
      <p className={s.text}>
        <Icon icon={icon} size="md" className={s[tone]} />
        <span>{children}</span>
      </p>
      {action}
    </div>
  );
}
