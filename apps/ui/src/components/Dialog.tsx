import { X } from "lucide-react";
import { Dialog as D } from "radix-ui";
import { useRef, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { useBackToClose } from "@/lib/useBackToClose";
import { cx } from "@/lib/cx";
import { Button, IconButton } from "./Button";
import { InDialog, usePortalContainer } from "./portal";
import s from "./Dialog.module.css";

/**
 * Dialogs (DESIGN.md §6.7): only for destructive confirmations, short focused forms and
 * blocking decisions. Radix traps focus, closes on Esc and returns focus to the trigger;
 * browser Back closes it too (§5.2). On phones it's a bottom sheet.
 */
export function Dialog({
  open,
  onOpenChange,
  title,
  description,
  children,
  footer,
  wide,
  history = true,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  title: string;
  description?: ReactNode;
  children?: ReactNode;
  footer?: ReactNode;
  wide?: boolean;
  /**
   * Back closes it (default). Off for a dialog that is itself about a pending navigation (the
   * unsaved-changes guard), where a history entry of its own would cancel that navigation.
   */
  history?: boolean;
}) {
  const { t } = useTranslation();
  const container = usePortalContainer();
  useBackToClose(open && history, () => onOpenChange(false));
  // Our dialogs open from state, not a Radix trigger, so Radix can't return focus on its own:
  // remember what had focus when it opened, and go back there (§6.7, §12.4).
  const opener = useRef<HTMLElement | null>(null);
  return (
    <D.Root open={open} onOpenChange={onOpenChange}>
      <D.Portal container={container}>
        <D.Overlay className={s.overlay} />
        <D.Content
          className={cx(s.content, wide && s.wide)}
          // Without a description the title alone names it; Radix wants that said explicitly.
          {...(description ? {} : { "aria-describedby": undefined })}
          onOpenAutoFocus={() => {
            opener.current = document.activeElement as HTMLElement | null;
          }}
          onCloseAutoFocus={(e) => {
            const to = opener.current;
            opener.current = null;
            if (!to?.isConnected) return;
            e.preventDefault();
            to.focus();
          }}
        >
          <div className={s.head}>
            <D.Title className={s.title}>{title}</D.Title>
            <D.Close asChild>
              <IconButton icon={X} label={t("common.close")} size="sm" tooltip={false} />
            </D.Close>
          </div>
          {description && <D.Description className={s.description}>{description}</D.Description>}
          <InDialog.Provider value={true}>
            {children && <div className={s.body}>{children}</div>}
            {footer && <div className={s.footer}>{footer}</div>}
          </InDialog.Provider>
        </D.Content>
      </D.Portal>
    </D.Root>
  );
}

/**
 * Confirmation for a destructive action: names the thing and the consequence (§6.7).
 * `error` shows inline; the dialog stays open so the user can retry or cancel.
 */
export function ConfirmDialog({
  open,
  onOpenChange,
  title,
  consequence,
  confirmLabel,
  onConfirm,
  busy,
  error,
  cancelLabel,
  confirmVariant = "dangerSolid",
  history,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  title: string;
  consequence: ReactNode;
  confirmLabel: string;
  onConfirm: () => void;
  busy?: boolean;
  error?: ReactNode;
  cancelLabel?: string;
  /** `primary` for a confirmation that isn't destructive (e.g. restart, import). */
  confirmVariant?: "dangerSolid" | "primary";
  history?: boolean;
}) {
  const { t } = useTranslation();
  return (
    <Dialog
      open={open}
      onOpenChange={onOpenChange}
      title={title}
      description={consequence}
      history={history}
      footer={
        <>
          <Button variant="ghost" onClick={() => onOpenChange(false)}>
            {cancelLabel ?? t("common.cancel")}
          </Button>
          <Button variant={confirmVariant} onClick={onConfirm} loading={busy}>
            {confirmLabel}
          </Button>
        </>
      }
    >
      {error}
    </Dialog>
  );
}