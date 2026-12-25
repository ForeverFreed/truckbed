import { Tabs as T } from "radix-ui";
import type { ReactNode } from "react";
import { cx } from "@/lib/cx";
import shared from "@/styles/shared.module.css";
import s from "./Tabs.module.css";

/** In-page tabs (Radix: arrow keys move between tabs). The selected value belongs in the URL (§5.2). */
export function Tabs({
  value,
  onValueChange,
  tabs,
  label,
  children,
}: {
  value: string;
  onValueChange: (value: string) => void;
  tabs: { value: string; label: ReactNode }[];
  label: string;
  children?: ReactNode;
}) {
  return (
    <T.Root value={value} onValueChange={onValueChange} activationMode="manual">
      <T.List className={s.list} aria-label={label}>
        {tabs.map((tab) => (
          <T.Trigger key={tab.value} value={tab.value} className={cx(s.tab, shared.fingertip)}>
            {tab.label}
          </T.Trigger>
        ))}
      </T.List>
      {children}
    </T.Root>
  );
}

/**
 * Content of the selected tab, inside its `Tabs` (render only the active one to avoid needless
 * fetches). The tab's `aria-controls` names it. Not a focus stop of its own: its content is,
 * and a panel-sized stop would be a D-pad target the size of the page.
 */
export function TabPanel({ value, children }: { value: string; children: ReactNode }) {
  return (
    <T.Content value={value} className={s.panel} tabIndex={undefined}>
      {children}
    </T.Content>
  );
}
