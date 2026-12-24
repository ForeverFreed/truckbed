import { Check } from "lucide-react";
import { Checkbox as Cb, RadioGroup as RG, Switch as Sw } from "radix-ui";
import { useId, type ReactNode } from "react";
import { Icon } from "./Icon";
import s from "./Toggle.module.css";

/** On/off setting that applies immediately (Radix Switch). */
export function Switch({
  checked,
  onCheckedChange,
  label,
  description,
  disabled,
}: {
  checked: boolean;
  onCheckedChange: (checked: boolean) => void;
  label: ReactNode;
  description?: ReactNode;
  disabled?: boolean;
}) {
  const id = useId();
  return (
    <div className={s.row}>
      <Sw.Root
        id={id}
        className={s.switch}
        checked={checked}
        onCheckedChange={onCheckedChange}
        disabled={disabled}
        aria-describedby={description ? `${id}-d` : undefined}
      >
        <Sw.Thumb className={s.thumb} />
      </Sw.Root>
      <span className={s.labels}>
        <label htmlFor={id} className={s.label}>
          {label}
        </label>
        {description && (
          <span id={`${id}-d`} className={s.description}>
            {description}
          </span>
        )}
      </span>
    </div>
  );
}

/** A checkbox with its label (Radix Checkbox). Enter ticks it like Space does: it is a remote's OK (DESIGN.md §12.4). */
export function Checkbox({
  checked,
  onCheckedChange,
  label,
  description,
  disabled,
}: {
  checked: boolean;
  onCheckedChange: (checked: boolean) => void;
  label: ReactNode;
  description?: ReactNode;
  disabled?: boolean;
}) {
  const id = useId();
  return (
    <div className={s.row}>
      <Cb.Root
        id={id}
        className={s.checkbox}
        checked={checked}
        onCheckedChange={(v) => onCheckedChange(v === true)}
        onKeyDown={(e) => {
          if (e.key === "Enter" && !e.repeat) onCheckedChange(!checked);
        }}
        disabled={disabled}
        aria-describedby={description ? `${id}-d` : undefined}
      >
        <Cb.Indicator className={s.check}>
          <Icon icon={Check} size="sm" />
        </Cb.Indicator>
      </Cb.Root>
      <span className={s.labels}>
        <label htmlFor={id} className={s.label}>
          {label}
        </label>
        {description && (
          <span id={`${id}-d`} className={s.description}>
            {description}
          </span>
        )}
      </span>
    </div>
  );
}

/** One of a few options, all visible (Radix RadioGroup). */
export function RadioGroup<T extends string>({
  value,
  onValueChange,
  options,
  label,
  disabled,
}: {
  value: T;
  onValueChange: (value: T) => void;
  /** `disabled`: an option that can't be picked here; its description should say why. */
  options: { value: T; label: ReactNode; description?: ReactNode; disabled?: boolean }[];
  label: string;
  disabled?: boolean;
}) {
  const id = useId();
  return (
    <fieldset className={s.group}>
      <legend className={s.legend}>{label}</legend>
      <RG.Root className={s.options} value={value} onValueChange={(v) => onValueChange(v as T)} disabled={disabled}>
        {options.map((o) => (
          <div key={o.value} className={s.row}>
            <RG.Item
              id={`${id}-${o.value}`}
              value={o.value}
              className={s.radio}
              disabled={o.disabled}
              aria-describedby={o.description ? `${id}-${o.value}-d` : undefined}
            >
              <RG.Indicator className={s.dot} />
            </RG.Item>
            <span className={s.labels}>
              <label htmlFor={`${id}-${o.value}`} className={s.label}>
                {o.label}
              </label>
              {o.description && (
                <span id={`${id}-${o.value}-d`} className={s.description}>
                  {o.description}
                </span>
              )}
            </span>
          </div>
        ))}
      </RG.Root>
    </fieldset>
  );
}
