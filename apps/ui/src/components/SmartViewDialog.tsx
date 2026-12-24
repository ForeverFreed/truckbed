import { useTranslation } from "react-i18next";
import { hasCode } from "@/api/client";
import { errorText } from "@/lib/errors";
import { NameDialog } from "./NameDialog";

const MAX_NAME = 80;

/**
 * Name a smart view (DESIGN.md §10): save the current library view to the sidebar, or rename
 * one.
 */
export default function SmartViewDialog({
  mode,
  initialName,
  onSubmit,
  onClose,
}: {
  mode: "create" | "rename";
  initialName: string;
  onSubmit: (name: string) => Promise<unknown>;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  return (
    <NameDialog
      title={mode === "rename" ? t("views.renameTitle") : t("views.saveTitle")}
      description={mode === "create" ? t("views.saveHelp") : undefined}
      label={t("views.name")}
      confirmLabel={mode === "rename" ? t("views.renameConfirm") : t("views.saveConfirm")}
      requiredText={t("views.nameRequired")}
      maxLength={MAX_NAME}
      initialName={initialName}
      onSubmit={onSubmit}
      failureText={(e) => (hasCode(e, "view_limit") ? t("views.tooMany") : errorText(e))}
      onClose={onClose}
    />
  );
}
