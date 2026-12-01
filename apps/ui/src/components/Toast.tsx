import { X } from "lucide-react";
import { Toast as T } from "radix-ui";
import { useSyncExternalStore } from "react";
import { useTranslation } from "react-i18next";
import { cx } from "@/lib/cx";
import { IconButton } from "./Button";
import s from "./Toast.module.css";

/**
 * Toasts (DESIGN.md §6.8): only for the result of the user's own action. 5 s, or 8 s with an
 * action (Undo) or for errors; hovering or focusing pauses the timer (Radix). Max 3 shown.
 */
type ToastData = {
  id: number;
  title: string;
  description?: string;
  tone?: "default" | "error";
  action?: { label: string; onClick: () => void };
};

let toasts: ToastData[] = [];
let nextId = 1;
const listeners = new Set<() => void>();
const emit = () => listeners.forEach((l) => l());

export function toast(t: Omit<ToastData, "id">) {
  toasts = [...toasts, { ...t, id: nextId++ }].slice(-3);
  emit();
}

function dismiss(id: number) {
  toasts = toasts.filter((t) => t.id !== id);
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
              <button type="button" className={s.action} onClick={item.action.onClick}>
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
