import { X } from "lucide-react";
import { useTranslation } from "react-i18next";
import { IconButton } from "@/components/Button";
import s from "./ClearSearch.module.css";

/**
 * The clear button of a search field (DESIGN.md §6.5), over the field's end: put it after the
 * field, in the same positioned box, while there's something to clear. Focus goes back to the
 * field. `className` places it elsewhere than in a field of the usual height.
 */
export function ClearSearch({ onClear, className = s.clear }: { onClear: () => void; className?: string }) {
  const { t } = useTranslation();
  return (
    <IconButton
      icon={X}
      label={t("search.clear")}
      size="sm"
      className={className}
      onClick={(e) => {
        const field = e.currentTarget.parentElement?.querySelector("input");
        onClear();
        field?.focus();
      }}
    />
  );
}
