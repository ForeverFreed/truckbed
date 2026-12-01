import type { CSSProperties } from "react";
import { chapterTickPositions, type ChapterMarker } from "@/lib/playerMedia";
import s from "./ChapterTicks.module.css";

/**
 * Scrub-bar chapter boundary ticks (DESIGN.md §8). Placed inside the seek slider's track
 * overlay so each chapter start (`0 < startMs < duration`) marks a crisp notch without
 * intercepting pointer or keyboard input.
 */
export function ChapterTicks({ chapters, durationSec }: { chapters: readonly ChapterMarker[]; durationSec: number }) {
  const ticks = chapterTickPositions(chapters, durationSec);
  if (ticks.length === 0) return null;
  return (
    <span className={s.ticks} aria-hidden="true">
      {ticks.map((tick) => (
        <span
          key={tick.startMs}
          className={s.tick}
          style={{ "--tick": `${tick.percent}%` } as CSSProperties}
          data-chapter-start={tick.startMs}
        />
      ))}
    </span>
  );
}
