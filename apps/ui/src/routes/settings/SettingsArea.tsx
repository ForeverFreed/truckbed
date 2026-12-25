import { ChevronRight, Search as SearchIcon, type LucideIcon } from "lucide-react";
import { Suspense, useEffect, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Link, Navigate, NavLink, useParams, useSearchParams } from "react-router";
import { TextInput } from "@/components/Field";
import { Icon } from "@/components/Icon";
import { Page } from "@/components/Page";
import { Delayed, SkeletonText } from "@/components/Skeleton";
import { EmptyState, NotFound, PermissionDenied } from "@/components/States";
import { cx } from "@/lib/cx";
import type { SearchEntry } from "@/lib/settingsEntries";
import { matches } from "@/lib/settingsSchema";
import { usePageBack, usePageTitle, type Crumb } from "@/lib/pageTitle";
import { useDraft } from "@/lib/useDraft";
import { useMediaQuery } from "@/lib/useMediaQuery";
import { ClearSearch } from "@/routes/ClearSearch";
import shared from "@/styles/shared.module.css";
import s from "./Settings.module.css";

/** `subpages`: the page also answers `base/id/:sub` (a plugin's page). */
export type AreaPage = { id: string; label: string; icon: LucideIcon; content: ReactNode; subpages?: boolean };
export type { SearchEntry };

/**
 * A settings area (DESIGN.md §11): "My settings" or "Server". Left sub-nav with one page per
 * category and a search field on top; on phones the area's index is that list, and the top
 * bar's back link leads from each page to it (and from a page's subpage to that page). Search
 * lives in the URL (`?q=`) and covers every page of the area; picking a result opens its page
 * with `?field=` and focuses that field.
 */
export function SettingsArea({
  title,
  backLabel,
  parent,
  base,
  pages,
  entries,
  loading,
  failed,
  denied,
  notice,
  phoneFooter,
}: {
  title: string;
  /** The phone back link's text, when the short area name ("Server") would be unclear. */
  backLabel?: string;
  /** Phones: the page the area's list is reached from, for an area that isn't a tab itself. */
  parent?: Crumb;
  /** "/settings" or "/admin". */
  base: string;
  pages: AreaPage[];
  entries: SearchEntry[];
  /** Pages may still be appearing (the settings are loading): the list waits, and no page is called missing yet. */
  loading?: boolean;
  /** What to show when some pages couldn't be found out: in place of a page that isn't in `pages`. */
  failed?: ReactNode;
  /** Whether a page that isn't in `pages` exists for other users: it says "no access", not "nothing here". */
  denied?: (page: string) => boolean;
  /** Shown above every page (e.g. the restart notice). */
  notice?: ReactNode;
  /** Extra links at the end of the phone list (e.g. the Server area for a role that manages something). */
  phoneFooter?: ReactNode;
}) {
  const { t } = useTranslation();
  const { page, sub } = useParams();
  const [params] = useSearchParams();
  const q = params.get("q") ?? "";
  const field = params.get("field");
  const phone = !useMediaQuery("(min-width: 900px)");
  const current = pages.find((p) => p.id === page && (!sub || p.subpages));
  useHighlight(q ? null : field, page);
  // Phones have no sub-nav: the top bar leads one step up (subpage, page, the area's list).
  const up = !page ? parent : sub ? { to: `${base}/${page}`, label: current?.label ?? title } : { to: base, label: backLabel ?? title };
  usePageBack(phone ? (up ?? null) : null);

  const skeleton = (
    <Delayed>
      <SkeletonText lines={6} />
    </Delayed>
  );
  if (!page && !phone) {
    // The area's first page, once it's known which that is.
    if (loading) return <div className={s.loading}>{skeleton}</div>;
    if (pages[0]) return <Navigate to={`${base}/${pages[0].id}${q ? `?q=${encodeURIComponent(q)}` : ""}`} replace />;
  }

  const results = q.trim() ? <Results query={q} base={base} pages={pages} entries={entries} /> : null;
  /** The page list, whole: it never grows under someone's finger while the settings load. */
  const list = (compact: boolean) =>
    loading ? skeleton : <PageList pages={pages} base={base} compact={compact} label={t("settings.pagesOf", { area: title })} />;

  if (!page)
    // Phones: the area's index is its page list (with search).
    return (
      <Page title={title}>
        <SearchBox label={t("settings.searchLabel", { area: title })} />
        {results ?? (
          <>
            {list(false)}
            {failed}
            {phoneFooter}
          </>
        )}
      </Page>
    );

  const missing = !pages.some((p) => p.id === page);
  const body = current ? (
    <Suspense fallback={null}>{current.content}</Suspense>
  ) : loading ? (
    <div className={s.loading}>{skeleton}</div>
  ) : missing && failed ? (
    failed
  ) : missing && denied?.(page) ? (
    <PermissionDenied />
  ) : (
    <NotFound title={t("states.pageNotFoundTitle")} body={t("states.pageNotFoundBody")} />
  );

  return (
    <div className={s.area}>
      {!phone && (
        <aside className={s.subnav} aria-label={t("settings.areaNav", { area: title })}>
          <p className={s.areaTitle}>{title}</p>
          <SearchBox label={t("settings.searchLabel", { area: title })} />
          {list(true)}
        </aside>
      )}
      <div className={s.content}>
        {results}
        {/* Kept mounted (hidden) while searching, so unsaved edits survive a search. */}
        <div hidden={Boolean(results)}>
          {notice}
          {body}
        </div>
      </div>
    </div>
  );
}

function SearchBox({ label }: { label: string }) {
  const { t } = useTranslation();
  const [params, setParams] = useSearchParams();
  const q = params.get("q") ?? "";
  const set = (value: string) =>
    setParams(
      (p) => {
        const n = new URLSearchParams(p);
        n.delete("field");
        if (value) n.set("q", value);
        else n.delete("q");
        return n;
      },
      { replace: true },
    );
  // The URL lags behind fast typing on slow devices; the draft keeps every keystroke.
  const [text, setText] = useDraft(q, set);
  return (
    <div className={s.search} role="search">
      <Icon icon={SearchIcon} size="sm" className={s.searchIcon} />
      <TextInput
        type="search"
        className={cx(s.searchInput, text && s.searchInputClear)}
        aria-label={label}
        placeholder={t("settings.searchPlaceholder")}
        data-page-search
        value={text}
        onChange={(e) => setText(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Escape" && text) {
            e.preventDefault();
            setText("");
          }
        }}
      />
      {text && <ClearSearch onClear={() => setText("")} />}
    </div>
  );
}

function PageList({ pages, base, compact, label }: { pages: AreaPage[]; base: string; compact?: boolean; label: string }) {
  return (
    <nav aria-label={label}>
      <ul className={compact ? s.navList : s.phoneList}>
        {pages.map((p) => (
          <li key={p.id}>
            <NavLink to={`${base}/${p.id}`} className={cx(compact ? s.navLink : s.phoneLink, shared.fingertip)}>
              <Icon icon={p.icon} size="md" />
              <span className={s.navLabel}>{p.label}</span>
              {!compact && <Icon icon={ChevronRight} size="sm" className={s.chevron} />}
            </NavLink>
          </li>
        ))}
      </ul>
    </nav>
  );
}

function Results({ query, base, pages, entries }: { query: string; base: string; pages: AreaPage[]; entries: SearchEntry[] }) {
  const { t } = useTranslation();
  const [, setParams] = useSearchParams();
  const heading = t("settings.resultsTitle", { query: query.trim() });
  usePageTitle(heading, [], { restore: true });
  const found = entries.filter((e) => matches(query, [e.title, e.description, e.id, ...(e.terms ?? [])]));
  const groups = pages.map((p) => ({ page: p, items: found.filter((e) => e.page === p.id) })).filter((g) => g.items.length > 0);
  return (
    <div className={s.results}>
      <h1 className={s.resultsTitle}>{heading}</h1>
      {groups.length === 0 ? (
        <EmptyState
          title={t("settings.noMatches", { query: query.trim() })}
          action={
            <button type="button" className={s.clearLink} onClick={() => setParams({}, { replace: true })}>
              {t("search.clear")}
            </button>
          }
        >
          {t("settings.noMatchesHelp")}
        </EmptyState>
      ) : (
        groups.map((g) => (
          <section key={g.page.id} className={s.group} aria-labelledby={`results-${g.page.id}`}>
            <h2 id={`results-${g.page.id}`} className={s.groupTitle}>
              {g.page.label}
            </h2>
            <ul className={s.resultList}>
              {g.items.map((e) => (
                <li key={e.id}>
                  <Link to={`${base}/${g.page.id}?field=${encodeURIComponent(e.id)}`} className={s.result}>
                    <span className={s.resultTitle}>{e.title}</span>
                    {e.description && <span className={s.resultHelp}>{e.description}</span>}
                  </Link>
                </li>
              ))}
            </ul>
          </section>
        ))
      )}
    </div>
  );
}

/**
 * Scroll to the field named by `?field=`, focus it and mark it for a few seconds. The page's
 * content may still be loading: retries for up to 3 s.
 */
function useHighlight(field: string | null, page: string | undefined) {
  useEffect(() => {
    if (!field) return;
    let frame = 0;
    let clear = 0;
    const started = performance.now();
    const attempt = () => {
      const el = document.getElementById(`setting-${field}`);
      // A field whose control is still loading (`aria-busy`) has nothing to focus yet.
      if (!el || el.offsetParent === null || el.getAttribute("aria-busy") === "true") {
        if (performance.now() - started < 3000) frame = requestAnimationFrame(attempt);
        return;
      }
      el.scrollIntoView({ block: "center" });
      el.setAttribute("data-highlight", "");
      el.querySelector<HTMLElement>("input:not([disabled]), button:not([disabled]), textarea, a[href]")?.focus({ preventScroll: true });
      clear = window.setTimeout(() => el.removeAttribute("data-highlight"), 4000);
    };
    // After the shell's own effects, which move focus to <main> on navigation.
    const start = window.setTimeout(attempt, 50);
    return () => {
      window.clearTimeout(start);
      cancelAnimationFrame(frame);
      window.clearTimeout(clear);
    };
  }, [field, page]);
}
