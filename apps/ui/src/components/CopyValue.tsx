import { Copy } from "lucide-react";
import { useTranslation } from "react-i18next";
import { copyText } from "@/lib/copyText";
import { cx } from "@/lib/cx";
import shared from "@/styles/shared.module.css";
import { Icon } from "./Icon";
import s from "./CopyValue.module.css";

/**
 * A technical value (path, id) in mono, middle-truncated with the full value on hover, and
 * copied on click with brief "Copied" feedback (DESIGN.md §6.4, §10).
 */
export function CopyValue({ value }: { value: string }) {
  const { t } = useTranslation();
  const cut = value.length > 64 ? Math.floor(value.length / 2) : -1;
  return (
    <button type="button" className={cx(s.value, shared.fingertip)} title={value} onClick={() => void copyText(value)} aria-label={t("common.copyValue", { value })}>
      {cut > 0 ? (
        <>
          <span className={s.start}>{value.slice(0, cut)}</span>
          <span className={s.end}>{value.slice(cut)}</span>
        </>
      ) : (
        <span className={s.whole}>{value}</span>
      )}
      <Icon icon={Copy} size="sm" className={s.icon} />
    </button>
  );
}
