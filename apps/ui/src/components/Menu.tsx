import { Check } from "lucide-react";
import { ContextMenu as CM, DropdownMenu as DM } from "radix-ui";
import type { ReactElement, ReactNode } from "react";
import { cx } from "@/lib/cx";
import { Icon } from "./Icon";
import s from "./Menu.module.css";
import { usePortalContainer } from "./portal";

/**
 * Menus (DESIGN.md §6.6): Radix does focus, typeahead and arrow keys; this file does the
 * look. Keep menus to ~8 items, grouped with separators, destructive items last.
 */

type ItemProps = {
  children: ReactNode;
  onSelect?: () => void;
  /** Keyboard shortcut hint, shown right-aligned in mono. */
  shortcut?: string;
  danger?: boolean;
  disabled?: boolean;
  /** Keep the menu open after selecting (for steppers like subtitle timing). */
  keepOpen?: boolean;
};

export function Menu({
  trigger,
  children,
  align = "end",
  side = "bottom",
  label,
  open,
  onOpenChange,
  focusOnClose,
}: {
  trigger: ReactElement;
  children: ReactNode;
  align?: "start" | "center" | "end";
  side?: "top" | "bottom";
  label?: string;
  /** Controlled open state (e.g. a card's long-press opens its menu). */
  open?: boolean;
  onOpenChange?: (open: boolean) => void;
  /** Where focus goes when it closes, instead of the trigger (a card's link, not its ⋯). */
  focusOnClose?: () => HTMLElement | null;
}) {
  const container = usePortalContainer();
  return (
    <DM.Root modal={false} open={open} onOpenChange={onOpenChange}>
      <DM.Trigger asChild>{trigger}</DM.Trigger>
      <DM.Portal container={container}>
        <DM.Content
          className={s.content}
          align={align}
          side={side}
          sideOffset={6}
          collisionPadding={8}
          aria-label={label}
          onCloseAutoFocus={(e) => {
            const to = focusOnClose?.();
            if (!to) return;
            e.preventDefault();
            to.focus();
          }}
        >
          {children}
        </DM.Content>
      </DM.Portal>
    </DM.Root>
  );
}

export function MenuItem({ children, onSelect, shortcut, danger, disabled, keepOpen }: ItemProps) {
  return (
    <DM.Item
      className={cx(s.item, danger && s.danger)}
      onSelect={(e) => {
        if (keepOpen) e.preventDefault();
        onSelect?.();
      }}
      disabled={disabled}
    >
      <span className={s.text}>{children}</span>
      {shortcut && <kbd className={s.shortcut}>{shortcut}</kbd>}
    </DM.Item>
  );
}

/** A menu item that navigates: renders its child (a router `Link`) as the item. */
export function MenuLinkItem({ children }: { children: ReactElement }) {
  return (
    <DM.Item className={s.item} asChild>
      {children}
    </DM.Item>
  );
}

/** A toggle in a menu (e.g. column visibility). Stays open on select. */
export function MenuCheckboxItem({
  checked,
  onCheckedChange,
  children,
  disabled,
}: {
  checked: boolean;
  onCheckedChange: (checked: boolean) => void;
  children: ReactNode;
  disabled?: boolean;
}) {
  return (
    <DM.CheckboxItem
      checked={checked}
      onCheckedChange={onCheckedChange}
      disabled={disabled}
      className={cx(s.item, s.checkable)}
      onSelect={(e) => e.preventDefault()}
    >
      <DM.ItemIndicator className={s.indicator}>
        <Icon icon={Check} size="sm" />
      </DM.ItemIndicator>
      <span className={s.text}>{children}</span>
    </DM.CheckboxItem>
  );
}

export function MenuSeparator() {
  return <DM.Separator className={s.separator} />;
}

export function MenuLabel({ children }: { children: ReactNode }) {
  return <DM.Label className={s.label}>{children}</DM.Label>;
}

export function MenuRadioGroup({ value, onValueChange, children }: { value: string; onValueChange: (v: string) => void; children: ReactNode }) {
  return (
    <DM.RadioGroup value={value} onValueChange={onValueChange}>
      {children}
    </DM.RadioGroup>
  );
}

export function MenuRadioItem({ value, children }: { value: string; children: ReactNode }) {
  return (
    <DM.RadioItem value={value} className={cx(s.item, s.checkable)} onSelect={(e) => e.preventDefault()}>
      <DM.ItemIndicator className={s.indicator}>
        <Icon icon={Check} size="sm" />
      </DM.ItemIndicator>
      <span className={s.text}>{children}</span>
    </DM.RadioItem>
  );
}

/** Right-click / long-press menu around `children`. Pair it with a visible ⋯ button (§2.3). */
export function ContextMenu({ children, content }: { children: ReactElement; content: ReactNode }) {
  const container = usePortalContainer();
  return (
    <CM.Root>
      <CM.Trigger asChild>{children}</CM.Trigger>
      <CM.Portal container={container}>
        <CM.Content className={s.content} collisionPadding={8}>
          {content}
        </CM.Content>
      </CM.Portal>
    </CM.Root>
  );
}

export function ContextMenuItem({ children, onSelect, shortcut, danger, disabled }: ItemProps) {
  return (
    <CM.Item className={cx(s.item, danger && s.danger)} onSelect={onSelect} disabled={disabled}>
      <span className={s.text}>{children}</span>
      {shortcut && <kbd className={s.shortcut}>{shortcut}</kbd>}
    </CM.Item>
  );
}

export function ContextMenuSeparator() {
  return <CM.Separator className={s.separator} />;
}