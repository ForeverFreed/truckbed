import { useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { isApiError } from "@/api/client";
import { useChangePassword } from "@/api/queries";
import { errorText } from "@/lib/errors";
import { Button } from "./Button";
import { Dialog } from "./Dialog";
import { Field, Form, FormError, TextInput } from "./Field";
import s from "./ProfileMenu.module.css";
import { toast } from "./Toast";

/** Change your own password: a short focused form (DESIGN.md §6.7). */
export default function ChangePasswordDialog({ open, onOpenChange }: { open: boolean; onOpenChange: (open: boolean) => void }) {
  const { t } = useTranslation();
  const [current, setCurrent] = useState("");
  const [next, setNext] = useState("");
  const [confirm, setConfirm] = useState("");
  const [errors, setErrors] = useState<{ current?: string; next?: string; confirm?: string; form?: string }>({});
  const change = useChangePassword();

  const close = (v: boolean) => {
    onOpenChange(v);
    if (!v) {
      setCurrent("");
      setNext("");
      setConfirm("");
      setErrors({});
      change.reset();
    }
  };

  const submit = (e: FormEvent) => {
    e.preventDefault();
    const errs: typeof errors = {};
    if (!current) errs.current = t("profile.currentRequired");
    if (next.length < 8) errs.next = t("auth.passwordTooShort");
    if (next !== confirm) errs.confirm = t("auth.passwordsDiffer");
    setErrors(errs);
    if (Object.keys(errs).length) return;
    change.mutate(
      { currentPassword: current, newPassword: next },
      {
        onSuccess: () => {
          close(false);
          toast({ title: t("profile.passwordChanged") });
        },
        onError: (err) =>
          setErrors(
            isApiError(err, 403) || isApiError(err, 401) ? { current: t("profile.currentWrong") } : { form: errorText(err) },
          ),
      },
    );
  };

  return (
    <Dialog open={open} onOpenChange={close} title={t("profile.changePassword")}>
      <Form onSubmit={submit}>
        <Field label={t("profile.currentPassword")} error={errors.current}>
          {(p) => (
            <TextInput {...p} type="password" autoComplete="current-password" value={current} onChange={(e) => setCurrent(e.target.value)} autoFocus />
          )}
        </Field>
        <Field label={t("profile.newPassword")} helper={t("auth.passwordHelp")} error={errors.next}>
          {(p) => <TextInput {...p} type="password" autoComplete="new-password" value={next} onChange={(e) => setNext(e.target.value)} />}
        </Field>
        <Field label={t("profile.confirmPassword")} error={errors.confirm}>
          {(p) => <TextInput {...p} type="password" autoComplete="new-password" value={confirm} onChange={(e) => setConfirm(e.target.value)} />}
        </Field>
        <FormError>{errors.form}</FormError>
        <div className={s.actions}>
          <Button variant="ghost" onClick={() => close(false)}>
            {t("common.cancel")}
          </Button>
          <Button type="submit" variant="primary" loading={change.isPending}>
            {t("profile.changePassword")}
          </Button>
        </div>
      </Form>
    </Dialog>
  );
}