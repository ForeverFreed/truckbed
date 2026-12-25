import type { LucideIcon } from "lucide-react";
import { Slot } from "radix-ui";
import { useEffect, useRef, type ComponentProps, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { announce } from "@/lib/announce";
import { cx } from "@/lib/cx";
import shared from "@/styles/shared.module.css";
import s from "./Button.module.css";
import { Icon } from "./Icon";
import { Tooltip } from "./Tooltip";

/**
 * Buttons (DESIGN.md §6.1). One `primary` per view. Labels are verbs. Async actions pass
 * `loading`: the label keeps its width and stays the button's name, a spinner shows, the page's
 * announcer says that it works (what is inside a button can't be a live region), and clicks are
 * ignored.
 * `asChild` styles a child element (a router `Link`) as a button.
 */
export type ButtonProps = Omit<ComponentProps<"button">, "children"> & {
  /** `overlay`: over video or artwork. */
  variant?: "primary" | "secondary" | "ghost" | "danger" | "dangerSolid" | "overlay";
  size?: "sm" | "md" | "lg";
  icon?: LucideIcon;
  loading?: boolean;
  asChild?: boolean;
  children?: ReactNode;
};

export function Button({
  variant = "secondary",
  size = "md",
  icon,
  loading = false,
  asChild = false,
  className,
  children,
  disabled,
  type = "button",
  ...rest
}: ButtonProps) {
  const { t } = useTranslation();
  const working = t("common.working");
  const was = useRef(loading);
  useEffect(() => {
    // Not for a button that shows up at work: nobody pressed it.
    const started = loading && !was.current;
    was.current = loading;
    return started ? announce(working) : undefined;
  }, [loading, working]);
  const classes = cx(s.button, s[variant], s[size], loading && s.loading, className);
  if (asChild) {
    return (
      <Slot.Root className={classes} {...rest}>
        {children}
      </Slot.Root>
    );
  }
  return (
    <button
      type={type}
      className={classes}
      disabled={disabled}
      aria-disabled={loading || undefined}
      aria-busy={loading || undefined}
      {...rest}
      onClick={loading ? (e) => e.preventDefault() : rest.onClick}
    >
      {icon && <Icon icon={icon} size={size === "lg" ? "lg" : "md"} className={s.label} />}
      {children !== undefined && <span className={s.label}>{children}</span>}
      {loading && <span className={cx(s.spinner, shared.spin)} aria-hidden="true" />}
    </button>
  );
}

const ICON_SIZE = { sm: s.iconSm, md: s.iconMd, lg: s.iconLg };

/**
 * Icon-only button: always has an accessible label and a tooltip (DESIGN.md §4.10).
 * `tooltip={false}` is only for the exceptions §4.10 lists.
 */
export function IconButton({
  icon,
  label,
  variant = "ghost",
  size = "md",
  pressed,
  className,
  tooltip = true,
  ...rest
}: Omit<ComponentProps<"button">, "children"> & {
  icon: LucideIcon;
  label: string;
  variant?: "ghost" | "secondary" | "primary" | "overlay";
  size?: "sm" | "md" | "lg";
  pressed?: boolean;
  tooltip?: boolean;
}) {
  const button = (
    <button
      type="button"
      aria-label={label}
      aria-pressed={pressed}
      className={cx(s.iconButton, s[variant], ICON_SIZE[size], className)}
      {...rest}
    >
      <Icon icon={icon} size={size === "lg" ? "lg" : "md"} />
    </button>
  );
  return tooltip ? <Tooltip content={label}>{button}</Tooltip> : button;
}
