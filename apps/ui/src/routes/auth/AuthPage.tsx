import type { ReactNode } from "react";
import { usePageTitle } from "@/lib/pageTitle";
import s from "@/routes/Auth.module.css";

/**
 * A signed-out page (DESIGN.md §11, signed-out pages): the logo, a title, and one short form
 * or a result. Same frame as the sign-in page.
 */
export function AuthPage({ title, lead, wide, children }: { title: string; lead?: ReactNode; wide?: boolean; children?: ReactNode }) {
  usePageTitle(title);
  return (
    <main className={s.page}>
      <div className={wide ? `${s.card} ${s.wide}` : s.card}>
        <img src="/favicon.svg" alt="" className={s.logo} />
        <h1 className={s.title}>{title}</h1>
        {lead && <p className={s.lead}>{lead}</p>}
        {children}
      </div>
    </main>
  );
}
