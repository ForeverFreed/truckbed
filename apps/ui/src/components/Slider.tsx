import { Slider as S } from "radix-ui";
import type { CSSProperties, ReactNode } from "react";
import { cx } from "@/lib/cx";
import s from "./Slider.module.css";

/**
 * A single-value slider (Radix: arrow keys, Home/End, PageUp/Down). `onValueCommit` fires on
 * release, for values that are expensive to apply (seeking). `buffered` (0–1) draws a
 * second fill behind the value, for media.
 */
export function Slider({
  value,
  max,
  step = 1,
  onValueChange,
  onValueCommit,
  label,
  valueText,
  buffered,
  trackOverlay,
  className,
  size = "md",
}: {
  value: number;
  max: number;
  step?: number;
  onValueChange: (value: number) => void;
  onValueCommit?: (value: number) => void;
  label: string;
  valueText?: string;
  buffered?: number;
  /** Optional overlay inside the track (e.g. chapter boundary ticks). */
  trackOverlay?: ReactNode;
  className?: string;
  size?: "md" | "lg";
}) {
  return (
    <S.Root
      className={cx(s.root, s[size], className)}
      value={[value]}
      max={max > 0 ? max : 1}
      step={step}
      onValueChange={(v) => onValueChange(v[0] ?? 0)}
      onValueCommit={(v) => onValueCommit?.(v[0] ?? 0)}
    >
      <S.Track className={s.track}>
        {buffered !== undefined && (
          <span className={s.buffered} style={{ "--buffered": `${Math.min(1, Math.max(0, buffered)) * 100}%` } as CSSProperties} />
        )}
        <S.Range className={s.range} />
        {trackOverlay}
      </S.Track>
      <S.Thumb className={s.thumb} aria-label={label} aria-valuetext={valueText} />
    </S.Root>
  );
}
