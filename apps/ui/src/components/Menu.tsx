import { Check } from "lucide-react";
import { ContextMenu as CM, DropdownMenu as DM } from "radix-ui";
import { cloneElement, createContext, useContext, useState, type ReactElement, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { useNavigate } from "react-router";
import { cx } from "@/lib/cx";
import { useMediaQuery } from "@/lib/useMediaQuery";
import { Dialog } from "./Dialog";
import { Icon } from "./Icon";
import s from "./Menu.module.css";
import { usePortalContainer } from "./portal";

/**
 * Menus (DESIGN.md §6.6): Radix does focus, typeahead and arrow keys; this file does the
 * look. Keep menus to ~8 items, grouped with separators, destructive items last.
 *
 * On phones (below `sm`) a menu opens as a bottom sheet instead (§6.7, §12.2): the same
 * items, full width and thumb-sized, in the Dialog's sheet. Callers don't change.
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

type MenuProps = {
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
};

/** Inside a bottom sheet: items are plain buttons, and choosing one closes the sheet first. */
const Sheet = createContext<{ select: (action?: () => void) => void } | null>(null);
/** What a sheet's trigger opens (an attribute value, not copy). */
const HASPOPUP = "dialog";
const SheetRadio = createContext<{ value: string; onValueChange: (v: string) => void } | null>(null);

export function Menu(props: MenuProps) {
  const sheet = useMediaQuery("(max-width: 599px)");
  return sheet ? <MenuSheet {...props} /> : <MenuPopup {...props} />;
}

function MenuPopup({ trigger, children, align = "end", side = "bottom", label, open, onOpenChange, focusOnClose }: MenuProps) {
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

function MenuSheet({ trigger, children, label, open, onOpenChange }: MenuProps) {
  const { t } = useTranslation();
  const [own, setOwn] = useState(false);
  const shown = open ?? own;
  const setShown = (next: boolean) => {
    setOwn(next);
    onOpenChange?.(next);
  };
  const select = (action?: () => void) => {
    setShown(false);
    if (!action) return;
    // Closing pops the sheet's history entry (Dialog, useBackToClose). Act once that Back has
    // landed, so an action that navigates doesn't race it.
    let done = false;
    const run = () => {
      if (done) return;
      done = true;
      window.removeEventListener("popstate", run);
      action();
    };
    window.addEventListener("popstate", run);
    window.setTimeout(run, 300);
  };
  return (
    <>
      {cloneElement(trigger as ReactElement<Record<string, unknown>>, {
        onClick: () => setShown(true),
        "aria-haspopup": HASPOPUP,
        "aria-expanded": shown,
      })}
      <Dialog open={shown} onOpenChange={setShown} title={label ?? t("common.moreActions")}>
        <Sheet.Provider value={{ select }}>
          <div className={s.sheet}>{children}</div>
        </Sheet.Provider>
      </Dialog>
    </>
  );
}

export function MenuItem({ children, onSelect, shortcut, danger, disabled, keepOpen }: ItemProps) {
  const sheet = useContext(Sheet);
  if (sheet)
    return (
      <button
        type="button"
        className={cx(s.item, s.sheetItem, danger && s.danger)}
        disabled={disabled}
        onClick={() => (keepOpen ? onSelect?.() : sheet.select(onSelect))}
      >
        <span className={s.text}>{children}</span>
      </button>
    );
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
export function MenuLinkItem({ children }: { children: ReactElement<{ to?: string; className?: string }> }) {
  const sheet = useContext(Sheet);
  const navigate = useNavigate();
  if (sheet) {
    const to = children.props.to;
    return cloneElement(children as ReactElement<Record<string, unknown>>, {
      className: cx(s.item, s.sheetItem),
      onClick: (e: { preventDefault: () => void }) => {
        e.preventDefault();
        if (to) sheet.select(() => void navigate(to));
      },
    });
  }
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
  const sheet = useContext(Sheet);
  if (sheet)
    return (
      <button
        type="button"
        role="checkbox"
        aria-checked={checked}
        disabled={disabled}
        className={cx(s.item, s.sheetItem, s.checkable)}
        onClick={() => onCheckedChange(!checked)}
      >
        {checked && (
          <span className={s.indicator}>
            <Icon icon={Check} size="sm" />
          </span>
        )}
        <span className={s.text}>{children}</span>
      </button>
    );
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
  return useContext(Sheet) ? <div role="separator" className={s.separator} /> : <DM.Separator className={s.separator} />;
}

export function MenuLabel({ children }: { children: ReactNode }) {
  return useContext(Sheet) ? <p className={s.label}>{children}</p> : <DM.Label className={s.label}>{children}</DM.Label>;
}

export function MenuRadioGroup({ value, onValueChange, children }: { value: string; onValueChange: (v: string) => void; children: ReactNode }) {
  if (useContext(Sheet))
    return (
      <SheetRadio.Provider value={{ value, onValueChange }}>
        <div role="radiogroup" className={s.sheet}>
          {children}
        </div>
      </SheetRadio.Provider>
    );
  return (
    <DM.RadioGroup value={value} onValueChange={onValueChange}>
      {children}
    </DM.RadioGroup>
  );
}

export function MenuRadioItem({ value, children }: { value: string; children: ReactNode }) {
  const radio = useContext(SheetRadio);
  if (radio)
    return (
      <button
        type="button"
        role="radio"
        aria-checked={radio.value === value}
        className={cx(s.item, s.sheetItem, s.checkable)}
        onClick={() => radio.onValueChange(value)}
      >
        {radio.value === value && (
          <span className={s.indicator}>
            <Icon icon={Check} size="sm" />
          </span>
        )}
        <span className={s.text}>{children}</span>
      </button>
    );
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
