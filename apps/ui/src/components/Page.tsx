import type { ReactNode } from "react";
import { cx } from "@/lib/cx";
import { InPage, usePageTitle, type Crumb } from "@/lib/pageTitle";
import s from "./Page.module.css";

/**
 * Page anatomy (DESIGN.md §5.3): header (title + primary action + view controls), optional
 * toolbar, content. Nothing else; no footers. Sets the document and top-bar title.
 */
export function Page({
  title,
  hideTitle,
  crumbs,
  actions,
  toolbar,
  children,
  wide,
  fill,
}: {
  title: string;
  /** The page draws its own <h1> (e.g. over artwork). */
  hideTitle?: boolean;
  /** Breadcrumb for the top bar: the pages above this one. */
  crumbs?: Crumb[];
  actions?: ReactNode;
  toolbar?: ReactNode;
  children: ReactNode;
  /** Edge to edge (artwork pages): no side padding. */
  wide?: boolean;
  /** Exactly as tall as the screen leaves it, so its last child (a plugin page's frame) fills the rest. */
  fill?: boolean;
}) {
  usePageTitle(title, crumbs);
  return (
    <div className={cx(s.page, wide && s.wide, fill && s.fill)}>
      {!hideTitle && (
        <header className={s.header}>
          <h1 className={s.title}>{title}</h1>
          {actions && <div className={s.actions}>{actions}</div>}
        </header>
      )}
      {toolbar && <div className={s.toolbar}>{toolbar}</div>}
      <InPage.Provider value={true}>{children}</InPage.Provider>
    </div>
  );
}

/** A titled section inside a page. */
export function Section({ title, actions, children, id }: { title: string; actions?: ReactNode; children: ReactNode; id?: string }) {
  return (
    <section className={s.section} aria-labelledby={id}>
      <div className={s.sectionHead}>
        <h2 id={id} className={s.sectionTitle}>
          {title}
        </h2>
        {actions && <div className={s.actions}>{actions}</div>}
      </div>
      {children}
    </section>
  );
}