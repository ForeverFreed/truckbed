import type { ReactNode } from "react";

/**
 * A control's short visible label with a longer name for screen readers: "Remove" on screen,
 * "Remove Laptop key" read out. Goes inside the button or link. Both are whole phrases from
 * the locale file, and the spoken one contains the visible words (WCAG 2.5.3).
 */
export function SpokenLabel({ spoken, children }: { spoken: string; children: ReactNode }) {
  return (
    <>
      <span aria-hidden="true">{children}</span>
      <span className="visually-hidden">{spoken}</span>
    </>
  );
}
