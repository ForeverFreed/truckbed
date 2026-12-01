import type { LucideIcon } from "lucide-react";
import type { ReactNode } from "react";
import { cx } from "@/lib/cx";
import { Icon } from "./Icon";
import s from "./Badge.module.css";

/**
 * Small label (DESIGN.md §6.9). Neutral unless it shows status; a status badge always has an
 * icon or text, never colour alone (§4.1).
 */
export function Badge({
  children,
  tone = "neutral",
  icon,
}: {
  children: ReactNode;
  tone?: "neutral" | "accent" | "success" | "warning" | "danger" | "info";
  icon?: LucideIcon;
}) {
  return (
    <span className={cx(s.badge, s[tone])}>
      {icon && <Icon icon={icon} size="sm" />}
      {children}
    </span>
  );
}

/** A filter chip: toggleable, with an optional count (§6.9). */
export function Chip({
  children,
  pressed,
  onPressedChange,
  count,
}: {
  children: ReactNode;
  pressed?: boolean;
  onPressedChange?: (pressed: boolean) => void;
  count?: number;
}) {
  if (!onPressedChange) return <span className={s.chip}>{children}</span>;
  return (
    <button type="button" className={cx(s.chip, s.toggle)} aria-pressed={pressed} onClick={() => onPressedChange(!pressed)}>
      {children}
      {count !== undefined && <span className={s.count}>{count}</span>}
    </button>
  );
}
