import { useState } from "react";
import { useTranslation } from "react-i18next";
import { errorText } from "@/lib/errors";
import { Button } from "./Button";
import { Dialog } from "./Dialog";
import { Field, Form, FormError, TextInput } from "./Field";

const MAX_NAME = 80;

/**
 * Name a smart view (DESIGN.md §10): save the current library view to the sidebar, or rename
 * one. A short focused form, so a dialog (§6.7). Input survives a failed save (§6.5).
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
  const [name, setName] = useState(initialName);
  const [error, setError] = useState<string | null>(null);
  const [failed, setFailed] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const submit = () => {
    const trimmed = name.trim();
    if (!trimmed) return setError(t("views.nameRequired"));
    setError(null);
    setFailed(null);
    setBusy(true);
    onSubmit(trimmed)
      .catch((e: unknown) => setFailed(errorText(e)))
      .finally(() => setBusy(false));
  };

  return (
    <Dialog
      open
      onOpenChange={(open) => !open && onClose()}
      title={mode === "rename" ? t("views.renameTitle") : t("views.saveTitle")}
      description={mode === "create" ? t("views.saveHelp") : undefined}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            {t("common.cancel")}
          </Button>
          <Button variant="primary" loading={busy} onClick={submit}>
            {mode === "rename" ? t("views.renameConfirm") : t("views.saveConfirm")}
          </Button>
        </>
      }
    >
      <Form
        onSubmit={(e) => {
          e.preventDefault();
          submit();
        }}
      >
        <Field label={t("views.name")} error={error}>
          {(props) => (
            <TextInput
              {...props}
              // A one-field dialog: the field is what you came to type in.
              autoFocus
              value={name}
              maxLength={MAX_NAME}
              onChange={(e) => setName(e.target.value)}
              onBlur={() => setError(name.trim() ? null : t("views.nameRequired"))}
            />
          )}
        </Field>
        <FormError>{failed}</FormError>
      </Form>
    </Dialog>
  );
}
