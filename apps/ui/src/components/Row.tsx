import { ChevronLeft, ChevronRight } from "lucide-react";
import { useRef, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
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
        <IconButton icon={ChevronLeft} label={t("rows.previous")} variant="secondary" className={s.prev} onClick={() => page(-1)} tabIndex={-1} tooltip={false} />
        <ul ref={list} className={shape === "poster" ? s.posters : s.landscapes}>
          {children}
        </ul>
        <IconButton icon={ChevronRight} label={t("rows.next")} variant="secondary" className={s.next} onClick={() => page(1)} tabIndex={-1} tooltip={false} />
      </div>
    </section>
  );
}

/** One card in a row. */
export function RowItem({ children }: { children: ReactNode }) {
  return <li className={s.item}>{children}</li>;
}

/** Card widths per shape, for image requests (matches the CSS below). */
export const ROW_WIDTH = { poster: 180, landscape: 320 } as const;
