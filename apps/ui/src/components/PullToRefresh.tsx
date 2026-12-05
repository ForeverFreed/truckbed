import { RotateCw } from "lucide-react";
import { useEffect, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { cx } from "@/lib/cx";
import shared from "@/styles/shared.module.css";
import { Icon } from "./Icon";
import s from "./PullToRefresh.module.css";

/** How far a finger has to pull, from the token (DESIGN.md §12.2). */
const distance = () => parseFloat(getComputedStyle(document.documentElement).getPropertyValue("--pull-distance")) || 64;

/**
 * Pull-to-refresh (DESIGN.md §12.2) for list pages (home, a library, search): pulling down
 * with a finger at the top of the page and letting go past `--pull-distance` refetches the
 * page's queries (TanStack Query's active ones). Touch only: mouse and pen never trigger it.
 * The browser's own pull-to-reload is off (`overscroll-behavior-y` in base.css).
 */
export function PullToRefresh() {
  const qc = useQueryClient();
  const { t } = useTranslation();
  const [pull, setPull] = useState(0);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    let start: { x: number; y: number } | null = null;
    let pulled = 0;
    const onStart = (e: TouchEvent) => {
      const touch = e.touches[0];
      start = e.touches.length === 1 && touch && window.scrollY <= 0 ? { x: touch.clientX, y: touch.clientY } : null;
      pulled = 0;
    };
    const onMove = (e: TouchEvent) => {
      const touch = e.touches[0];
      if (!start || !touch) return;
      const dy = touch.clientY - start.y;
      // Down, more than sideways (a row swipe isn't a pull), still at the top.
      const next = dy > 0 && dy > Math.abs(touch.clientX - start.x) && window.scrollY <= 0 ? Math.min(dy / 2, distance() * 1.5) : 0;
      if (next !== pulled) {
        pulled = next;
        setPull(next);
      }
    };
    const onEnd = () => {
      if (start && pulled >= distance()) {
        setBusy(true);
        void qc.refetchQueries({ type: "active" }).finally(() => setBusy(false));
      }
      start = null;
      pulled = 0;
      setPull(0);
    };
    window.addEventListener("touchstart", onStart, { passive: true });
    window.addEventListener("touchmove", onMove, { passive: true });
    window.addEventListener("touchend", onEnd);
    window.addEventListener("touchcancel", onEnd);
    return () => {
      window.removeEventListener("touchstart", onStart);
      window.removeEventListener("touchmove", onMove);
      window.removeEventListener("touchend", onEnd);
      window.removeEventListener("touchcancel", onEnd);
    };
  }, [qc]);

  const shown = busy ? distance() : pull;
  return (
    <div className={s.status} role="status">
      {(pull > 0 || busy) && (
        <div className={cx(s.pull, busy && s.busy, pull >= distance() && s.ready)} style={{ transform: `translateY(${shown}px)` }}>
          <span className={cx(s.icon, busy && shared.spin)} style={busy ? undefined : { transform: `rotate(${pull * 4}deg)` }}>
            <Icon icon={RotateCw} size="md" />
          </span>
          <span className="visually-hidden">{busy ? t("pull.refreshing") : pull >= distance() ? t("pull.release") : t("pull.pull")}</span>
        </div>
      )}
    </div>
  );
}
