import { useId, useState } from "react";
import { useTranslation } from "react-i18next";
import { useAfterPress } from "@/lib/afterPress";
import { errorText } from "@/lib/errors";
import { Button } from "./Button";
import { Dialog } from "./Dialog";
import { Field, Form, FormError, TextInput } from "./Field";

/**
 * Name something: a one-field dialog for making or renaming a named thing (a smart view, a
 * playlist). A short focused form, so a dialog (DESIGN.md §6.7). Input survives a failed save
 * (§6.5); `failureText` turns a failure into words, `errorText` by default.
 */
export function NameDialog({
  title,
  description,
  label,
  confirmLabel,
  requiredText,
  maxLength,
  initialName,
  onSubmit,
  onClose,
  failureText = errorText,
}: {
  title: string;
  description?: string;
  label: string;
  confirmLabel: string;
  /** Said when the name is left empty. */
  requiredText: string;
  maxLength: number;
  initialName: string;
  onSubmit: (name: string) => Promise<unknown>;
  onClose: () => void;
  failureText?: (e: unknown) => string;
}) {
  const { t } = useTranslation();
  const formId = useId();
  const [name, setName] = useState(initialName);
  const [error, setError] = useState<string | null>(null);
  const [failed, setFailed] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const check = useAfterPress(() => setError(name.trim() ? null : requiredText));

  const submit = () => {
    // Enter in the field submits too, and the button's busy state doesn't stop that.
    if (busy) return;
    const trimmed = name.trim();
    if (!trimmed) return setError(requiredText);
    setError(null);
    setFailed(null);
    setBusy(true);
    onSubmit(trimmed)
      .catch((e: unknown) => setFailed(failureText(e)))
      .finally(() => setBusy(false));
  };

  return (
    <Dialog
      open
      onOpenChange={(open) => !open && onClose()}
      title={title}
      description={description}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            {t("common.cancel")}
          </Button>
          <Button type="submit" form={formId} variant="primary" loading={busy}>
            {confirmLabel}
          </Button>
        </>
      }
    >
      <Form
        id={formId}
        onSubmit={(e) => {
          e.preventDefault();
          submit();
        }}
      >
        <Field label={label} error={error}>
          {(props) => (
            <TextInput
              {...props}
              // A one-field dialog: the field is what you came to type in.
              autoFocus
              value={name}
              maxLength={maxLength}
              onChange={(e) => setName(e.target.value)}
              onBlur={check}
            />
          )}
        </Field>
        <FormError>{failed}</FormError>
      </Form>
    </Dialog>
  );
}
