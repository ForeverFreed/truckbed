import { Slider as S } from "radix-ui";
import { useState, type CSSProperties, type KeyboardEvent, type PointerEvent, type ReactNode } from "react";
import { cx } from "@/lib/cx";
import shared from "@/styles/shared.module.css";
import s from "./Slider.module.css";

/**
 * A single-value slider (Radix: arrow keys, Home/End, PageUp/Down). `onValueCommit` fires on
 * release, for values that are expensive to apply (seeking). `buffered` (0–1) draws a
 * second fill behind the value, for media. `preview` shows where a click would land while a
 * mouse hovers: a lighter fill up to the pointer and a bubble with that value in words.
 * `onKeyDown` sees a key first: one it prevents doesn't move the thumb.
 */
export function Slider({
  value,
  max,
  step = 1,
  onValueChange,
  onValueCommit,
  onKeyDown,
  label,
  valueText,
  buffered,
  trackOverlay,
  preview,
  className,
  size = "md",
}: {
  value: number;
  max: number;
  step?: number;
  onValueChange: (value: number) => void;
  onValueCommit?: (value: number) => void;
  onKeyDown?: (e: KeyboardEvent) => void;
  label: string;
  valueText?: string;
  buffered?: number;
  /** Optional overlay inside the track (e.g. chapter boundary ticks). */
  trackOverlay?: ReactNode;
  /** Text for the value under the pointer (e.g. "12:04, Chapter 3"). */
  preview?: (value: number) => string;
  className?: string;
  size?: "md" | "lg";
}) {
  // Where the mouse is along the slider, 0–1 from its start. Touch has no hover.
  const [hover, setHover] = useState<number | null>(null);
  const range = max > 0 ? max : 1;
  const track = (e: PointerEvent<HTMLSpanElement>) => {
    if (!preview || e.pointerType === "touch") return;
    const box = e.currentTarget.getBoundingClientRect();
    if (box.width <= 0) return;
    const fromLeft = Math.min(1, Math.max(0, (e.clientX - box.left) / box.width));
    setHover(getComputedStyle(e.currentTarget).direction === "rtl" ? 1 - fromLeft : fromLeft);
  };
  const at = hover === null ? undefined : ({ "--hover": `${hover * 100}%` } as CSSProperties);
  return (
    <S.Root
      className={cx(s.root, s[size], shared.fingertip, className)}
      value={[value]}
      max={range}
      step={step}
      onValueChange={(v) => onValueChange(v[0] ?? 0)}
      onValueCommit={(v) => onValueCommit?.(v[0] ?? 0)}
      onKeyDown={onKeyDown}
      onPointerMove={track}
      onPointerLeave={() => setHover(null)}
    >
      <S.Track className={s.track}>
        {buffered !== undefined && (
          <span className={s.buffered} style={{ "--buffered": `${Math.min(1, Math.max(0, buffered)) * 100}%` } as CSSProperties} />
        )}
        {at && <span className={s.hoverFill} style={at} />}
        <S.Range className={s.range} />
        {trackOverlay}
      </S.Track>
      <S.Thumb className={s.thumb} aria-label={label} aria-valuetext={valueText} />
      {/* For the eye only: the thumb's own value text is what assistive tech reads. */}
      {at && preview && hover !== null && (
        <span className={s.preview} style={at} aria-hidden="true" data-slider-preview="">
          {preview(Math.round((hover * range) / step) * step)}
        </span>
      )}
    </S.Root>
  );
}
