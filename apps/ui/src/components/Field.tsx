import { CircleAlert } from "lucide-react";
import { useEffect, useId, useRef, useState, type ComponentProps, type ReactNode } from "react";
import { announce } from "@/lib/announce";
import { cx } from "@/lib/cx";
import shared from "@/styles/shared.module.css";
import s from "./Field.module.css";
import { Icon } from "./Icon";

type ControlProps = { id: string; "aria-describedby"?: string; "aria-invalid"?: boolean };

/**
 * A form field (DESIGN.md §6.5): label above, always visible; helper text below; an error
 * replaces the helper, in --danger-text with an icon. The control gets the ids it needs.
 */
export function Field({
  label,
  helper,
  error,
  optional,
  children,
  className,
}: {
  label: ReactNode;
  helper?: ReactNode;
  error?: ReactNode;
  /** Shown after the label, e.g. "(optional)". */
  optional?: ReactNode;
  children: (props: ControlProps) => ReactNode;
  className?: string;
}) {
  const id = useId();
  const note = error ? `${id}-error` : helper ? `${id}-help` : undefined;
  return (
    <div className={cx(s.field, className)}>
      <label htmlFor={id} className={s.label}>
        {label}
        {optional && <span className={s.optional}> {optional}</span>}
      </label>
      {children({ id, "aria-describedby": note, "aria-invalid": error ? true : undefined })}
      {error ? (
        <p id={`${id}-error`} className={s.error}>
          <Icon icon={CircleAlert} size="sm" />
          <span>{error}</span>
        </p>
      ) : (
        helper && (
          <p id={`${id}-help`} className={s.helper}>
            {helper}
          </p>
        )
      )}
    </div>
  );
}

/** Text input (also password, number, search). */
export function TextInput({ className, mono, ...props }: ComponentProps<"input"> & { mono?: boolean }) {
  return <input className={cx(s.input, shared.edge, mono && s.mono, className)} {...props} />;
}

/** Multi-line text (e.g. a list, one entry per line). */
export function TextArea({ className, mono, ...props }: ComponentProps<"textarea"> & { mono?: boolean }) {
  return <textarea className={cx(s.input, shared.edge, s.textarea, mono && s.mono, className)} {...props} />;
}

/**
 * An error for a whole form (not tied to one field), shown above its actions. Render it all the
 * time, empty while there is no error: a live region has to be there before its text (§13).
 */
export function FormError({ children }: { children: ReactNode }) {
  return (
    <p className={cx(s.error, shared.live)} role="alert">
      {children ? (
        <>
          <Icon icon={CircleAlert} size="sm" />
          <span>{children}</span>
        </>
      ) : null}
    </p>
  );
}

/**
 * Stack of fields with the standard spacing. When a submit finds a field wrong, here or on the
 * server, focus goes to the first one, where its error is read out (DESIGN.md §6.5). An error at
 * the field that has focus already is announced instead. The submit button has to be a real one
 * (`type="submit"`, with the form's id where it sits outside the form).
 */
export function Form({ className, onSubmit, ...props }: ComponentProps<"form">) {
  /** The submit whose answer is still to come: the form, and what had focus then. */
  const sent = useRef<{ form: HTMLFormElement; focus: Element | null } | null>(null);
  const unsay = useRef(() => {});
  // A submit that finds the same error again changes nothing else to render for.
  const [, setSubmits] = useState(0);
  const submit: ComponentProps<"form">["onSubmit"] = (e) => {
    unsay.current();
    sent.current = { form: e.currentTarget, focus: document.activeElement };
    setSubmits((n) => n + 1);
    onSubmit?.(e);
  };
  // After every render, as the errors arrive with one: at once, or with the server's answer.
  useEffect(() => {
    if (!sent.current) return;
    const { form, focus } = sent.current;
    const field = form.querySelector<HTMLElement>('[aria-invalid="true"]:not(:disabled)');
    // Someone who went on to another control meanwhile stays there.
    if (document.activeElement !== focus) sent.current = null;
    else if (field) {
      sent.current = null;
      if (field === focus) unsay.current = announce(document.getElementById(field.getAttribute("aria-describedby") ?? "")?.textContent ?? "");
      else field.focus();
    }
  });
  useEffect(() => () => unsay.current(), []);
  return <form className={cx(s.form, className)} noValidate {...props} onSubmit={submit} />;
}

/** Fields side by side on wide screens, stacked on narrow ones. */
export function FieldRow({ children }: { children: ReactNode }) {
  return <div className={s.row}>{children}</div>;
}
