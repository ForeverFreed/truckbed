import { Check, ChevronDown } from "lucide-react";
import { Select as S } from "radix-ui";
import { Icon } from "./Icon";
import { usePortalContainer } from "./portal";
import s from "./Select.module.css";

export type SelectOption = { value: string; label: string; description?: string };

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
  return (
    <S.Root value={value} onValueChange={onValueChange} disabled={disabled}>
      <S.Trigger className={s.trigger} id={id} aria-label={ariaLabel} aria-describedby={describedBy}>
        <S.Value />
        <S.Icon className={s.chevron}>
          <Icon icon={ChevronDown} size="sm" />
        </S.Icon>
      </S.Trigger>
      <S.Portal container={container}>
        <S.Content className={s.content} position="popper" sideOffset={4} collisionPadding={8}>
          <S.Viewport>
            {options.map((o) => (
              <S.Item key={o.value} value={o.value} className={s.item}>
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