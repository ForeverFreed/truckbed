import { ChevronDown } from "lucide-react";
import { Collapsible } from "radix-ui";
import { useState, type ReactNode } from "react";
import { Icon } from "./Icon";
import s from "./Disclosure.module.css";

/**
 * Sections collapsed by default: the details panel (technical media details, an error's
 * technical reason) and "Advanced" (DESIGN.md §2.3).
 */
export function Disclosure({
  summary,
  children,
  defaultOpen = false,
  open,
  onOpenChange,
  size = "md",
}: {
  summary: ReactNode;
  children: ReactNode;
  defaultOpen?: boolean;
  open?: boolean;
  onOpenChange?: (open: boolean) => void;
  size?: "sm" | "md";
}) {
  const [inner, setInner] = useState(defaultOpen);
  const isOpen = open ?? inner;
  return (
    <Collapsible.Root
      open={isOpen}
      onOpenChange={(v) => {
        setInner(v);
        onOpenChange?.(v);
      }}
      className={s.root}
    >
      <Collapsible.Trigger className={size === "sm" ? s.triggerSm : s.trigger}>
        <Icon icon={ChevronDown} size="sm" className={s.chevron} />
        {summary}
      </Collapsible.Trigger>
      <Collapsible.Content className={s.content}>{children}</Collapsible.Content>
    </Collapsible.Root>
  );
}
