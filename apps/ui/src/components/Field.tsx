import { CircleAlert } from "lucide-react";
import { useId, type ComponentProps, type ReactNode } from "react";
import { cx } from "@/lib/cx";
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
  return <input className={cx(s.input, mono && s.mono, className)} {...props} />;
}

/** Multi-line text (e.g. a list, one entry per line). */
export function TextArea({ className, mono, ...props }: ComponentProps<"textarea"> & { mono?: boolean }) {
  return <textarea className={cx(s.input, s.textarea, mono && s.mono, className)} {...props} />;
}

/** An error for a whole form (not tied to one field), shown above its actions. */
export function FormError({ children }: { children: ReactNode }) {
  if (!children) return null;
  return (
    <p className={s.error} role="alert">
      <Icon icon={CircleAlert} size="sm" />
      <span>{children}</span>
    </p>
  );
}

/** Stack of fields with the standard spacing. */
export function Form({ className, ...props }: ComponentProps<"form">) {
  return <form className={cx(s.form, className)} noValidate {...props} />;
}

/** Fields side by side on wide screens, stacked on narrow ones. */
export function FieldRow({ children }: { children: ReactNode }) {
  return <div className={s.row}>{children}</div>;
}
