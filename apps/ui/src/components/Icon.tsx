import type { LucideIcon } from "lucide-react";
import { cx } from "@/lib/cx";
import s from "./Icon.module.css";

/**
 * A Lucide icon at one of the three sizes (DESIGN.md §4.10), always with the app's stroke
 * width. Decorative: the control around it carries the accessible name.
 */
export function Icon({ icon: Glyph, size = "md", className }: { icon: LucideIcon; size?: "sm" | "md" | "lg"; className?: string }) {
  return <Glyph className={cx(s.icon, s[size], className)} strokeWidth={1.75} aria-hidden="true" focusable="false" />;
}
