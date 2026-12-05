import { Tabs as T } from "radix-ui";
import type { ReactNode } from "react";
import { NavLink } from "react-router";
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
          <T.Trigger key={tab.value} value={tab.value} className={s.tab}>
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

/** Tabs that are links (sections with their own URL). */
export function NavTabs({ tabs, label }: { tabs: { to: string; label: ReactNode; end?: boolean }[]; label: string }) {
  return (
    <nav aria-label={label}>
      <ul className={s.list}>
        {tabs.map((tab) => (
          <li key={tab.to}>
            <NavLink to={tab.to} end={tab.end} className={s.tab}>
              {tab.label}
            </NavLink>
          </li>
        ))}
      </ul>
    </nav>
  );
}