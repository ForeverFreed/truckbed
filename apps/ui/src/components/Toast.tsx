import { X } from "lucide-react";
import { Toast as T } from "radix-ui";
import { useSyncExternalStore } from "react";
import { useTranslation } from "react-i18next";
import { cx } from "@/lib/cx";
import shared from "@/styles/shared.module.css";
import { IconButton } from "./Button";
import s from "./Toast.module.css";

/**
 * Toasts (DESIGN.md §6.8): only for the result of the user's own action. 5 s, or 8 s with an
 * action (Undo) or for errors; hovering or focusing pauses the timer (Radix). Max 3 shown: a
 * new one replaces the oldest without an action, and while all three have one it waits for a
 * free place, so an Undo is never dropped.
 */
type ToastData = {
  id: number;
  title: string;
  description?: string;
  tone?: "default" | "error";
  action?: { label: string; onClick: () => void };
};

const MAX_SHOWN = 3;
let toasts: ToastData[] = [];
/** Toasts waiting for a place while every shown one has an action. */
let waiting: ToastData[] = [];
let nextId = 1;
const listeners = new Set<() => void>();
const emit = () => listeners.forEach((l) => l());

export function toast(t: Omit<ToastData, "id">) {
  const item = { ...t, id: nextId++ };
  if (toasts.length >= MAX_SHOWN) {
    const plain = toasts.find((x) => !x.action);
    if (!plain) {
      waiting = [...waiting, item];
      return;
    }
    toasts = toasts.filter((x) => x !== plain);
  }
  toasts = [...toasts, item];
  emit();
}

function dismiss(id: number) {
  toasts = toasts.filter((t) => t.id !== id);
  const [next, ...rest] = waiting;
  if (next) {
    toasts = [...toasts, next];
    waiting = rest;
  }
  emit();
}

export function Toaster() {
  const { t } = useTranslation();
  const list = useSyncExternalStore(
    (l) => {
      listeners.add(l);
      return () => listeners.delete(l);
    },
    () => toasts,
  );
  return (
    <T.Provider swipeDirection="down" label={t("common.notifications")}>
      {list.map((item) => (
        <T.Root
          key={item.id}
          className={cx(s.toast, item.tone === "error" && s.error)}
          duration={item.action || item.tone === "error" ? 8000 : 5000}
          type={item.tone === "error" ? "foreground" : "background"}
          onOpenChange={(open) => !open && dismiss(item.id)}
        >
          <div className={s.text}>
            <T.Title className={s.title}>{item.title}</T.Title>
            {item.description && <T.Description className={s.description}>{item.description}</T.Description>}
          </div>
          {item.action && (
            <T.Action asChild altText={item.action.label}>
              <button type="button" className={cx(s.action, shared.fingertip)} onClick={item.action.onClick}>
                {item.action.label}
              </button>
            </T.Action>
          )}
          <T.Close asChild>
            <IconButton icon={X} label={t("common.dismiss")} size="sm" tooltip={false} />
          </T.Close>
        </T.Root>
      ))}
      <T.Viewport className={s.viewport} />
    </T.Provider>
  );
}
