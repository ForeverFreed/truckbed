import { Check, ChevronDown } from "lucide-react";
import { Select as S } from "radix-ui";
import { useContext } from "react";
import { cx } from "@/lib/cx";
import shared from "@/styles/shared.module.css";
import { Icon } from "./Icon";
import { InDialog, usePortalContainer } from "./portal";
import s from "./Select.module.css";

/** `disabled`: an option that can't be picked here; its description should say why. */
export type SelectOption = { value: string; label: string; description?: string; disabled?: boolean };

/**
 * A single choice from a list (Radix Select). Label it with `Field` (pass `id`) or
 * `aria-label`. Radix doesn't allow an empty-string value: use a sentinel like "auto".
 */
export function Select({
  value,
  onValueChange,
  options,
  id,
  disabled,
  "aria-label": ariaLabel,
  "aria-describedby": describedBy,
}: {
  value: string;
  onValueChange: (value: string) => void;
  options: SelectOption[];
  id?: string;
  disabled?: boolean;
  "aria-label"?: string;
  "aria-describedby"?: string;
}) {
  const container = usePortalContainer();
  const inDialog = useContext(InDialog);
  return (
    <S.Root value={value} onValueChange={onValueChange} disabled={disabled}>
      <S.Trigger className={cx(s.trigger, shared.edge)} id={id} aria-label={ariaLabel} aria-describedby={describedBy}>
        <S.Value />
        <S.Icon className={s.chevron}>
          <Icon icon={ChevronDown} size="sm" />
        </S.Icon>
      </S.Trigger>
      <S.Portal container={container}>
        <S.Content className={cx(s.content, inDialog && s.overDialog)} position="popper" sideOffset={4} collisionPadding={8}>
          <S.Viewport>
            {options.map((o) => (
              <S.Item key={o.value} value={o.value} className={s.item} disabled={o.disabled}>
                <S.ItemIndicator className={s.indicator}>
                  <Icon icon={Check} size="sm" />
                </S.ItemIndicator>
                <span className={s.text}>
                  <S.ItemText>{o.label}</S.ItemText>
                  {o.description && <span className={s.description}>{o.description}</span>}
                </span>
              </S.Item>
            ))}
          </S.Viewport>
        </S.Content>
      </S.Portal>
    </S.Root>
  );
}