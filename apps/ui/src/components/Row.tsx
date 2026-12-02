import { ChevronLeft, ChevronRight } from "lucide-react";
import { useEffect, useRef, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import { isTv } from "@/lib/tv";
import { IconButton } from "./Button";
import s from "./Row.module.css";

/**
 * A horizontal shelf (DESIGN.md §6.3): title + "See all", then one line of same-shaped
 * cards that scrolls sideways (wheel/trackpad, swipe, arrow buttons on hover, D-pad focus).
 * Callers hide a row with no items; never render an empty shelf.
 */
export function Row({
  title,
  seeAll,
  shape,
  children,
}: {
  title: string;
  seeAll?: string;
  shape: "poster" | "landscape";
  children: ReactNode;
}) {
  const { t } = useTranslation();
  const list = useRef<HTMLUListElement>(null);
  // Which way the shelf can still scroll; an arrow only shows when it has somewhere to go.
  const [canScroll, setCanScroll] = useState({ prev: false, next: false });
  useEffect(() => {
    const el = list.current;
    if (!el) return;
    const update = () => {
      // RTL scrollLeft runs 0 → negative (Chromium 85+), so measure distance from the start.
      const from = Math.abs(el.scrollLeft);
      const prev = from > 1;
      const next = from + el.clientWidth < el.scrollWidth - 1;
      setCanScroll((c) => (c.prev === prev && c.next === next ? c : { prev, next }));
    };
    update();
    el.addEventListener("scroll", update, { passive: true });
    const resize = new ResizeObserver(update);
    resize.observe(el);
    const items = new MutationObserver(update);
    items.observe(el, { childList: true });
    return () => {
      el.removeEventListener("scroll", update);
      resize.disconnect();
      items.disconnect();
    };
  }, []);
  const page = (dir: 1 | -1) => {
    const el = list.current;
    if (!el) return;
    const rtl = getComputedStyle(el).direction === "rtl" ? -1 : 1;
    el.scrollBy({ left: dir * rtl * el.clientWidth * 0.85, behavior: "smooth" });
  };
  return (
    <section className={s.row} aria-label={title}>
      <div className={s.head}>
        <h2 className={s.title}>{title}</h2>
        {seeAll && (
          <Link to={seeAll} className={s.seeAll}>
            {t("common.seeAll")}
          </Link>
        )}
      </div>
      <div className={s.scroller}>
        {canScroll.prev && (
          <IconButton icon={ChevronLeft} label={t("rows.previous")} variant="secondary" className={s.prev} onClick={() => page(-1)} tabIndex={-1} tooltip={false} />
        )}
        <ul ref={list} className={shape === "poster" ? s.posters : s.landscapes} data-nav-group="row">
          {children}
        </ul>
        {canScroll.next && (
          <IconButton icon={ChevronRight} label={t("rows.next")} variant="secondary" className={s.next} onClick={() => page(1)} tabIndex={-1} tooltip={false} />
        )}
      </div>
    </section>
  );
}

/** One card in a row. */
export function RowItem({ children }: { children: ReactNode }) {
  return <li className={s.item}>{children}</li>;
}

const ROW_WIDTH = { poster: 180, landscape: 320 } as const;
const TV_ROW_WIDTH = { poster: 300, landscape: 540 } as const;

/** A row card's width per shape, for image requests (about the CSS's; bigger in 10-foot mode). */
export const rowWidth = (shape: "poster" | "landscape") => (isTv() ? TV_ROW_WIDTH : ROW_WIDTH)[shape];
