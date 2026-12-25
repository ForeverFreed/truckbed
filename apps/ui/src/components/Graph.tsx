import { useState, type KeyboardEvent, type PointerEvent } from "react";
import { useTranslation } from "react-i18next";
import { useAfterPress } from "@/lib/afterPress";
import s from "./Graph.module.css";
import "@/i18n/admin";

/** One value at one moment; `null`: nothing was measured then. */
export type GraphPoint = { at: number; value: number | null };

/** The latest, average and highest of the points that have a value. */
function summarize(points: GraphPoint[]): { now: number | null; average: number | null; peak: number | null } {
  const values = points.flatMap((p) => (p.value === null ? [] : [p.value]));
  const now = values[values.length - 1];
  if (now === undefined) return { now: null, average: null, peak: null };
  return {
    now,
    average: values.reduce((a, b) => a + b, 0) / values.length,
    peak: Math.max(...values),
  };
}

const W = 1000;
const H = 100;

/**
 * A line graph of one measurement over time (DESIGN.md §11, Server → Metrics), drawn as the
 * UI's own SVG: no chart library. Points further apart than `gapMs` have a gap between them.
 * The graph is a horizontal slider in ARIA terms: it starts on the newest point, and Left,
 * Right, Home and End move through the points, each read out as its time and value. Hovering
 * does the same with a pointer. Its title and figures are text, so it reads without the
 * drawing.
 */
export function Graph({
  title,
  note,
  points,
  from,
  to,
  gapMs,
  max,
  format,
  formatTime,
  range,
  startLabel,
  endLabel,
}: {
  title: string;
  /** One quiet line under the title (what the scale's top is, what is counted). */
  note?: string;
  points: GraphPoint[];
  /** Unix ms the x axis starts and ends at. */
  from: number;
  to: number;
  gapMs: number;
  /** The top of the scale (the bottom is 0). */
  max: number;
  format: (value: number) => string;
  formatTime: (at: number) => string;
  /** The range as a phrase for the summary: "over the last hour". */
  range: string;
  startLabel: string;
  endLabel: string;
}) {
  const { t } = useTranslation();
  const measured = points.filter((p): p is { at: number; value: number } => p.value !== null);
  const [cursor, setCursor] = useState<number | null>(null);
  // The readout can go from two lines back to one, which moves what is below the graph.
  const leave = useAfterPress(() => setCursor(null));
  const { now, average, peak } = summarize(points);
  const shown = cursor === null ? null : (measured[Math.min(cursor, measured.length - 1)] ?? null);
  const scale = max > 0 ? max : 1;
  const x = (at: number) => ((at - from) / Math.max(1, to - from)) * W;
  const y = (v: number) => H - (Math.min(Math.max(v, 0), scale) / scale) * H;

  // Line and area, broken where nothing was measured.
  type Measured = { at: number; value: number };
  const runs: Measured[][] = [];
  let run: Measured[] = [];
  for (const p of points) {
    const prev = run[run.length - 1];
    if (p.value === null || (prev && p.at - prev.at > gapMs)) {
      if (run.length) runs.push(run);
      run = [];
    }
    if (p.value !== null) run.push({ at: p.at, value: p.value });
  }
  if (run.length) runs.push(run);
  const xy = (p: Measured) => `${x(p.at).toFixed(1)} ${y(p.value).toFixed(1)}`;
  // A run of one point is drawn as a short level stroke, so it shows.
  const drawn = runs.map((r) => (r.length === 1 && r[0] ? [r[0], { at: r[0].at + gapMs / 2, value: r[0].value }] : r));
  const line = drawn.map((r) => r.map((p, i) => `${i ? "L" : "M"}${xy(p)}`).join("")).join("");
  const area = drawn
    .map((r) => {
      const first = r[0];
      const end = r[r.length - 1];
      if (!first || !end) return "";
      return `M${x(first.at).toFixed(1)} ${H}${r.map((p) => `L${xy(p)}`).join("")}L${x(end.at).toFixed(1)} ${H}Z`;
    })
    .join("");

  const summary =
    now === null || average === null || peak === null
      ? t("metrics.nothingMeasured", { range })
      : t("metrics.summary", { now: format(now), average: format(average), peak: format(peak), range });
  const last = measured.length - 1;
  const move = (e: KeyboardEvent) => {
    if (last < 0) return;
    const at = cursor ?? last;
    const next = e.key === "ArrowLeft" ? at - 1 : e.key === "ArrowRight" ? at + 1 : e.key === "Home" ? 0 : e.key === "End" ? last : null;
    if (next === null) {
      if (e.key === "Escape" && cursor !== null) {
        e.preventDefault();
        setCursor(null);
      }
      return;
    }
    e.preventDefault();
    setCursor(Math.min(Math.max(next, 0), last));
  };
  const hover = (e: PointerEvent<HTMLDivElement>) => {
    if (last < 0) return;
    const box = e.currentTarget.getBoundingClientRect();
    const at = from + ((e.clientX - box.left) / Math.max(1, box.width)) * (to - from);
    let best = 0;
    measured.forEach((p, i) => {
      const current = measured[best];
      if (current && Math.abs(p.at - at) < Math.abs(current.at - at)) best = i;
    });
    setCursor(best);
  };

  return (
    <figure className={s.graph}>
      <figcaption className={s.head}>
        <span className={s.title}>{title}</span>
        <span className={s.readout}>
          {shown ? t("metrics.pointText", { time: formatTime(shown.at), value: format(shown.value) }) : now === null ? t("metrics.noFigure") : t("metrics.nowValue", { value: format(now) })}
        </span>
      </figcaption>
      {note && <p className={s.note}>{note}</p>}
      <div
        className={s.plot}
        role="slider"
        tabIndex={0}
        aria-label={title}
        aria-orientation="horizontal"
        aria-valuemin={0}
        aria-valuemax={Math.max(0, last)}
        aria-valuenow={Math.max(0, cursor ?? last)}
        aria-valuetext={shown ? t("metrics.pointText", { time: formatTime(shown.at), value: format(shown.value) }) : summary}
        onKeyDown={move}
        onBlur={leave}
        onPointerMove={hover}
        onPointerLeave={() => setCursor(null)}
      >
        <span className={s.scaleTop}>{format(max)}</span>
        <svg className={s.svg} viewBox={`0 0 ${W} ${H}`} preserveAspectRatio="none" aria-hidden="true" focusable="false">
          <line className={s.grid} x1={0} x2={W} y1={H / 2} y2={H / 2} />
          <line className={s.base} x1={0} x2={W} y1={H} y2={H} />
          <path className={s.area} d={area} />
          <path className={s.line} d={line} />
          {shown && <line className={s.cursor} x1={x(shown.at)} x2={x(shown.at)} y1={0} y2={H} />}
        </svg>
      </div>
      <div className={s.axis} aria-hidden="true">
        <span>{startLabel}</span>
        <span>{endLabel}</span>
      </div>
      <p className={s.summary}>
        {average === null || peak === null ? t("metrics.noFigures") : t("metrics.averagePeak", { average: format(average), peak: format(peak) })}
      </p>
    </figure>
  );
}
