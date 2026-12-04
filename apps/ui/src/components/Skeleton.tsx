import { useEffect, useState, type CSSProperties, type ReactNode } from "react";
import { cx } from "@/lib/cx";
import s from "./Skeleton.module.css";

/** A placeholder block in the shape of what's loading (DESIGN.md §6.10). */
export function Skeleton({ className, style }: { className?: string; style?: CSSProperties }) {
  return <span className={cx(s.skeleton, className)} style={style} data-skeleton="" aria-hidden="true" />;
}

/** Lines of text-shaped skeleton. */
export function SkeletonText({ lines = 3 }: { lines?: number }) {
  return (
    <span className={s.lines} data-skeleton="" aria-hidden="true">
      {Array.from({ length: lines }, (_, i) => (
        <span key={i} className={cx(s.skeleton, s.line)} />
      ))}
    </span>
  );
}

/**
 * Shows nothing for the first 300 ms of a load, then `children` (the skeleton): no flicker
 * on fast responses (§6.10).
 */
export function Delayed({ children, ms = 300 }: { children: ReactNode; ms?: number }) {
  const [shown, setShown] = useState(false);
  useEffect(() => {
    const t = window.setTimeout(() => setShown(true), ms);
    return () => window.clearTimeout(t);
  }, [ms]);
  return shown ? <>{children}</> : null;
}
