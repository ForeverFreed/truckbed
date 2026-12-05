import type { ReactNode } from "react";
import { cx } from "@/lib/cx";
import s from "./Facts.module.css";

/**
 * Label and value pairs (`dt` and `dd` children) in two aligned columns: a file's details, a
 * version, a graphics card. `mono` sets every value in the mono face (technical values,
 * DESIGN.md §4.3); `stack` puts each label above its value on phones, for long values.
 */
export function Facts({ mono, stack, className, children }: { mono?: boolean; stack?: boolean; className?: string; children: ReactNode }) {
  return <dl className={cx(s.facts, mono && s.mono, stack && s.stack, className)}>{children}</dl>;
}
