import { Minus, Plus } from "lucide-react";
import { useTranslation } from "react-i18next";
import { formatNumber } from "@/lib/format";
import { IconButton } from "./Button";
import { Dialog } from "./Dialog";
import s from "./ColumnWidths.module.css";

/** What a press adds or takes, in px: a few of them make a difference that shows. */
const STEP = 40;

/**
 * A table's column widths by clicks alone (DESIGN.md §6.4), for who can't drag a column's edge
 * or has no handle to drag (touch).
 */
export function ColumnWidths({
  open,
  onOpenChange,
  columns,
  max,
  onResize,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  columns: { id: string; label: string; width: number; min: number }[];
  max: number;
  onResize: (id: string, width: number) => void;
}) {
  const { t } = useTranslation();
  return (
    <Dialog open={open} onOpenChange={onOpenChange} title={t("table.widths")}>
      <ul className={s.list}>
        {columns.map((c, i) => {
          const to = (width: number) => onResize(c.id, Math.min(max, Math.max(c.min, width)));
          const value = `width-${c.id}`;
          return (
            <li key={c.id} className={s.row}>
              <span className={s.label}>{c.label}</span>
              {/* At a limit a button stays focusable: focus would be lost with it. */}
              <IconButton
                icon={Minus}
                label={t("table.narrower", { column: c.label })}
                aria-describedby={value}
                aria-disabled={c.width <= c.min || undefined}
                onClick={() => to(c.width - STEP)}
              />
              <span id={value} className={s.value}>
                {/* The first column also takes the room the others leave. */}
                {t(i === 0 ? "table.widthAtLeast" : "table.width", { width: formatNumber(c.width) })}
              </span>
              <IconButton
                icon={Plus}
                label={t("table.wider", { column: c.label })}
                aria-describedby={value}
                aria-disabled={c.width >= max || undefined}
                onClick={() => to(c.width + STEP)}
              />
            </li>
          );
        })}
      </ul>
    </Dialog>
  );
}
