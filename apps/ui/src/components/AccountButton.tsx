import { Slot } from "radix-ui";
import { lazy, Suspense, useEffect, useState, type KeyboardEvent, type PointerEvent } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import { afterPress } from "@/lib/afterPress";
import { sayPartMissing } from "@/lib/chunkErrors";
import { cx } from "@/lib/cx";
import { useUser } from "@/lib/session";
import shared from "@/styles/shared.module.css";
import s from "./AccountButton.module.css";
import { Optional } from "./Boundary";
import type { ControlProps } from "./Tooltip";

// Menus (Radix + floating-ui) load after first paint; the account menu is the shell's only one.
const ProfileMenu = lazy(() => import("./ProfileMenu").then((m) => ({ default: m.ProfileMenu })));

/**
 * A user's profile picture, or their initial without one (or while it fails to load).
 * Decorative: the name is always written next to it or in the control's label.
 */
export function Avatar({ name, src, size = "sm" }: { name: string; src?: string | null; size?: "sm" | "lg" }) {
  const [failed, setFailed] = useState<string | null>(null);
  const showImage = Boolean(src) && failed !== src;
  return (
    <span className={cx(s.avatar, size === "lg" && s.avatarLg)} aria-hidden="true">
      {showImage ? <img className={s.avatarImg} src={src ?? undefined} alt="" onError={() => setFailed(src ?? null)} /> : name.charAt(0).toUpperCase()}
    </span>
  );
}

/** What the button says of its menu while the menu's code is on its way, as Radix does after. */
const CLOSED = { "aria-haspopup": "menu", "aria-expanded": false } as const;
/** The keys that open a menu from its button. */
const OPENS = ["Enter", " ", "ArrowDown"];

/**
 * The top bar's account button (desktop/tablet), with the menu `ProfileMenu` puts on it.
 *
 * The button is part of the first paint, so the bar's controls never move for it, and it renders
 * beside the deferred menu, not inside it: it stays the element it was when the code arrives, with
 * its focus and a press that is under way. A press before that is remembered, and the menu opens once
 * it can, unless the viewer has moved on. Where the code is gone the button is a link to the account
 * pages, Sign out among them, in the same place.
 */
export function AccountButton() {
  const { t } = useTranslation();
  const user = useUser();
  const name = user.displayName || user.username;
  /** What the menu gives its button, once its code is here. */
  const [control, setControl] = useState<ControlProps | null>(null);
  const [open, setOpen] = useState(false);
  /** A press from before the menu's code was here: the button, and whether a key pressed it. */
  const [asked, setAsked] = useState<{ button: HTMLElement; byKey: boolean } | null>(null);
  const [gone, setGone] = useState(false);

  // In an effect: the menu is placed by the button, which has to have its props first.
  const arrived = control !== null;
  useEffect(() => {
    if (!arrived || !asked) return;
    // The key again, for the menu to hear: opened by one, it marks its first entry.
    if (asked.byKey) asked.button.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
    // Released on the button, a press gives it the focus, which would close a menu that is open by then.
    else afterPress(() => setOpen(true));
  }, [arrived, asked]);

  const avatar = <Avatar name={name} src={user.avatarUrl} />;
  const look = cx(s.trigger, shared.fingertip);
  if (gone)
    return (
      <Link to="/settings" className={look} aria-label={t("nav.profile")}>
        {avatar}
      </Link>
    );
  const waiting = {
    ...CLOSED,
    "aria-busy": asked !== null,
    onPointerDown: (e: PointerEvent<HTMLElement>) => {
      if (e.button === 0 && !e.ctrlKey) setAsked({ button: e.currentTarget, byKey: false });
    },
    onKeyDown: (e: KeyboardEvent<HTMLElement>) => {
      if (!OPENS.includes(e.key)) return;
      e.preventDefault();
      setAsked({ button: e.currentTarget, byKey: true });
    },
    onBlur: () => setAsked(null),
  };
  return (
    <>
      <Slot.Root {...(control ?? waiting)}>
        <button type="button" className={look} aria-label={t("profile.menuFor", { name })}>
          {avatar}
        </button>
      </Slot.Root>
      <Optional
        onFailed={() => {
          setGone(true);
          if (asked) sayPartMissing();
        }}
      >
        <Suspense fallback={null}>
          <ProfileMenu open={open} onOpenChange={setOpen} onControl={setControl} />
        </Suspense>
      </Optional>
    </>
  );
}
