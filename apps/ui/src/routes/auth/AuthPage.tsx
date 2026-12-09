import type { ReactNode } from "react";
import { ServerBrand } from "@/components/ServerMark";
import { cx } from "@/lib/cx";
import { usePageTitle } from "@/lib/pageTitle";
import s from "@/routes/Auth.module.css";

/**
 * A signed-out page (DESIGN.md §11.1): the server's logo or name, a title,
 * and one short form or a result. Same frame as the sign-in page.
 */
export function AuthPage({ title, lead, wide, children }: { title: string; lead?: ReactNode; wide?: boolean; children?: ReactNode }) {
  usePageTitle(title);
  return (
    <main className={s.page}>
      <div className={cx(s.card, wide && s.wide)}>
        <ServerBrand />
        <h1 className={s.title}>{title}</h1>
        {lead && <p className={s.lead}>{lead}</p>}
        {children}
      </div>
    </main>
  );
}
