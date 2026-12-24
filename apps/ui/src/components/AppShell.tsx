import {
  ChevronLeft,
  ChevronRight,
  Film,
  House,
  Library as LibraryIcon,
  ListFilter,
  ListVideo,
  PanelLeftClose,
  PanelLeftOpen,
  Puzzle,
  Search,
  Tv,
  User as UserIcon,
  type LucideIcon,
} from "lucide-react";
import { lazy, Suspense, useEffect, useEffectEvent, useRef, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Link, NavigationType, NavLink, useLocation, useNavigate, useNavigationType } from "react-router";
import { usePluginPages } from "@/api/extensions";
import { useLibraries, usePlaybackSessions, usePreferences, useViews } from "@/api/queries";
import { savedQueryParams } from "@/lib/libraryView";
import { cx } from "@/lib/cx";
import { openOverlay, useGlobalOverlay, useGlobalShortcuts } from "@/lib/globalShortcuts";
import { useBrand } from "@/lib/branding";
import { hasPreviousEntry, isPreviousEntry } from "@/lib/historyTrail";
import { useCurrentPage, usePageParent, type PageParent } from "@/lib/pageTitle";
import { useCan, usePlaylistsOn } from "@/lib/session";
import { useMediaQuery } from "@/lib/useMediaQuery";
import { platform } from "@/platform";
import type { ShellTab, ShellTabBar } from "@/platform/bridge";
import { Optional } from "./Boundary";
import { Button, IconButton } from "./Button";
import { Icon } from "./Icon";
import s from "./AppShell.module.css";
import { ServerMark } from "./ServerMark";
import { OfflineBanner } from "./States";
import { Tooltip } from "./Tooltip";

// Menus (Radix + floating-ui) load after first paint; the account menu is the shell's
// only one. Its trigger appears as soon as this small chunk arrives.
const ProfileMenu = lazy(() => import("./ProfileMenu").then((m) => ({ default: m.ProfileMenu })));
// Secondary to first paint: the problems indicator (Radix popover, for `manage_settings`) and the
// live event stream load after the shell.
const ProblemsIndicator = lazy(() => import("./ProblemsIndicator").then((m) => ({ default: m.ProblemsIndicator })));
const LiveEvents = lazy(() => import("./LiveEvents"));
// The command palette and the shortcut cheat sheet load on first use (DESIGN.md §10).
const CommandPalette = lazy(() => import("./CommandPalette"));
const ShortcutSheet = lazy(() => import("./ShortcutSheet"));

/** The phone Libraries tab covers the libraries, playlists and plugin pages, which phones reach through it. */
const inLibraries = (path: string) =>
  path === "/libraries" || path.startsWith("/library/") || path === "/playlists" || path.startsWith("/playlist/") || path.startsWith("/plugin/");
/** The phone Profile tab covers both settings areas (DESIGN.md §5.1: overflow goes in Profile). */
const inSettings = (path: string) => path.startsWith("/settings") || path.startsWith("/admin");

const SIDEBAR_KEY = "truckbed.sidebar";

/**
 * The app shell (DESIGN.md §5.1). `lg`+: persistent sidebar, collapsible to icons
 * (remembered). `md`: sidebar collapsed to icons by default. Below `md`: a bottom tab bar,
 * the UI's own or the one a shell draws (`ShellBridge.tabBar`).
 * Top bar: breadcrumb (on phones a back link to the page above), server problems
 * (`manage_settings`), active sessions (`manage_users`), search, profile. Nothing else.
 */
export function AppShell({ children }: { children: ReactNode }) {
  // Loaded once for the session: library views, cards and the details page all read them.
  usePreferences();
  const { t } = useTranslation();
  const phone = !useMediaQuery("(min-width: 900px)");
  const large = useMediaQuery("(min-width: 1200px)");
  const [pref, setPref] = useState(() => localStorage.getItem(SIDEBAR_KEY));
  const collapsed = pref ? pref === "collapsed" : !large;
  const toggle = () => {
    const next = collapsed ? "expanded" : "collapsed";
    localStorage.setItem(SIDEBAR_KEY, next);
    setPref(next);
  };
  useScrollRestoration();
  useGlobalShortcuts();
  const overlay = useGlobalOverlay();
  const closeOverlay = () => openOverlay(null);
  // The viewer asked for it, so its missing code is said (DESIGN.md §9); the page stays.
  const overlayGone = () => {
    closeOverlay();
    import("./Toast").then(
      ({ toast }) =>
        toast({
          title: t("states.outdatedTitle"),
          description: t("states.outdatedBody"),
          tone: "error",
          action: { label: t("common.reload"), onClick: () => window.location.reload() },
        }),
      () => undefined, // Toasts are missing too.
    );
  };

  return (
    <div className={cx(s.shell, phone ? s.phone : collapsed ? s.collapsed : s.expanded)}>
      <a className={s.skip} href="#main">
        {t("app.skipToContent")}
      </a>
      {!phone && <Sidebar collapsed={collapsed} onToggle={toggle} />}
      <div className={s.column}>
        <TopBar phone={phone} />
        <OfflineBanner />
        <main id="main" className={s.main} tabIndex={-1}>
          {children}
        </main>
      </div>
      {phone && (platform.tabBar ? <ShellTabs bar={platform.tabBar} /> : <TabBar />)}
      <Optional>
        <Suspense fallback={null}>
          <LiveEvents />
        </Suspense>
      </Optional>
      {overlay && (
        <Optional key={overlay} onFailed={overlayGone}>
          <Suspense fallback={null}>
            {overlay === "palette" && <CommandPalette onClose={closeOverlay} />}
            {overlay === "shortcuts" && <ShortcutSheet onClose={closeOverlay} />}
          </Suspense>
        </Optional>
      )}
    </div>
  );
}

/** The server's mark (or logo) and name, linking home (DESIGN.md §5.1). */
function Brand({ collapsed, wide }: { collapsed?: boolean; wide?: boolean }) {
  const { t } = useTranslation();
  const brand = useBrand();
  // Before a first visit's answer the name is unknown: the label still says what the link is.
  const name = brand?.name ?? t("app.name");
  return (
    // Named by its visible text (the server's name), so voice control matches what's on
    // screen; mark only when collapsed, then the label carries the same name.
    <Link to="/" className={cx(s.brand, wide && s.brandWide)} aria-label={collapsed ? name : undefined}>
      <ServerMark brand={brand} className={s.logo} />
      {!collapsed && <span className={s.brandName}>{brand?.name}</span>}
    </Link>
  );
}

function SideLink({
  to,
  icon,
  label,
  collapsed,
  end,
  match,
}: {
  to: string;
  icon: LucideIcon;
  label: string;
  collapsed: boolean;
  end?: boolean;
  /** Custom “this is the current page” test, when the URL prefix isn't enough. */
  match?: (path: string, search: URLSearchParams) => boolean;
}) {
  const { pathname, search } = useLocation();
  const inner = (
    <>
      <Icon icon={icon} size="lg" />
      {!collapsed && <span className={s.sideLabel}>{label}</span>}
    </>
  );
  const link = match ? (
    <Link to={to} className={s.sideLink} aria-label={collapsed ? label : undefined} aria-current={match(pathname, new URLSearchParams(search)) ? "page" : undefined}>
      {inner}
    </Link>
  ) : (
    // A plain string className (active state styled off aria-current): the collapsed link
    // sits in a Radix Slot (tooltip trigger), which can't merge NavLink's function form.
    <NavLink to={to} end={end} className={s.sideLink} aria-label={collapsed ? label : undefined}>
      {inner}
    </NavLink>
  );
  return <li>{collapsed ? <Tooltip content={label} side="right">{link}</Tooltip> : link}</li>;
}

function Sidebar({ collapsed, onToggle }: { collapsed: boolean; onToggle: () => void }) {
  const { t } = useTranslation();
  const libraries = useLibraries().data ?? [];
  const views = useViews().data ?? [];
  const playlists = usePlaylistsOn();
  const pluginPages = usePluginPages();
  return (
    <aside className={s.sidebar} aria-label={t("nav.sidebar")}>
      <Brand collapsed={collapsed} />
      <nav aria-label={t("nav.main")} className={s.sideNav}>
        <ul className={s.sideList}>
          <SideLink to="/" end icon={House} label={t("nav.home")} collapsed={collapsed} />
          <SideLink to="/search" icon={Search} label={t("nav.search")} collapsed={collapsed} />
        </ul>
        {libraries.length > 0 && (
          <ul className={s.sideList} aria-label={t("nav.libraries")}>
            {libraries.map((lib) => (
              <SideLink
                key={lib.id}
                to={`/library/${lib.id}`}
                icon={lib.kind === "movies" ? Film : Tv}
                label={lib.name}
                collapsed={collapsed}
                // A smart view of the library is its own entry below.
                match={(path, q) => path === `/library/${lib.id}` && !q.has("sv")}
              />
            ))}
          </ul>
        )}
        {playlists && (
          <ul className={s.sideList}>
            <SideLink
              to="/playlists"
              icon={ListVideo}
              label={t("nav.playlists")}
              collapsed={collapsed}
              match={(path) => path === "/playlists" || path.startsWith("/playlist/")}
            />
          </ul>
        )}
        {views.length > 0 && (
          <ul className={s.sideList} aria-label={t("views.sidebar")}>
            {views.map((v) => (
              <SideLink
                key={v.id}
                to={`/library/${v.libraryId}?${savedQueryParams(v.id, v.query).toString()}`}
                icon={ListFilter}
                label={v.name}
                collapsed={collapsed}
                match={(path, q) => path === `/library/${v.libraryId}` && q.get("sv") === String(v.id)}
              />
            ))}
          </ul>
        )}
        {pluginPages.length > 0 && (
          <ul className={s.sideList} aria-label={t("nav.pluginPages")}>
            {pluginPages.map((p) => (
              <SideLink key={p.to} to={p.to} icon={Puzzle} label={p.title} collapsed={collapsed} />
            ))}
          </ul>
        )}
      </nav>
      <div className={s.sideFoot}>
        <IconButton
          icon={collapsed ? PanelLeftOpen : PanelLeftClose}
          label={collapsed ? t("nav.expandSidebar") : t("nav.collapseSidebar")}
          onClick={onToggle}
        />
      </div>
    </aside>
  );
}

/**
 * Phones: the top bar's way to the page above (DESIGN.md §5.1). When that page is the history
 * entry right behind, it goes back to it, so the page returns where it was left.
 */
function BackLink({ parent }: { parent: PageParent }) {
  const { t } = useTranslation();
  const navigate = useNavigate();
  // A page with no fixed place above it: back to where the viewer came from, or Home when
  // this page is where the visit started.
  const history = parent === "history";
  const to = history ? "/" : parent.to;
  return (
    <Link
      to={to}
      className={s.back}
      aria-label={history ? undefined : t("nav.backTo", { page: parent.label })}
      onClick={(e) => {
        if (history ? !hasPreviousEntry() : !isPreviousEntry(to)) return;
        e.preventDefault();
        void navigate(-1);
      }}
    >
      <Icon icon={ChevronLeft} size="lg" className={s.backIcon} />
      <span className={s.backLabel}>{history ? t("common.back") : parent.label}</span>
    </Link>
  );
}

function TopBar({ phone }: { phone: boolean }) {
  const { t } = useTranslation();
  const { crumbs } = useCurrentPage();
  const parent = usePageParent();
  // The permissions the server asks for the problems list and the playback list.
  const seesProblems = useCan("manage_settings");
  const seesSessions = useCan("manage_users");
  const navigate = useNavigate();
  const back = phone && parent;
  return (
    <header className={s.topbar}>
      {back ? <BackLink parent={back} /> : phone && <Brand collapsed wide />}
      <nav className={s.crumbs} aria-label={t("nav.breadcrumb")}>
        {crumbs.length > 0 && !back && (
          <ol className={s.crumbList}>
            {crumbs.map((c) => (
              <li key={c.to} className={s.crumb}>
                <Link to={c.to}>{c.label}</Link>
                <Icon icon={ChevronRight} size="sm" className={s.crumbSep} />
              </li>
            ))}
          </ol>
        )}
      </nav>
      <div className={s.topActions}>
        {seesProblems && (
          <Optional>
            <Suspense fallback={null}>
              <ProblemsIndicator />
            </Suspense>
          </Optional>
        )}
        {seesSessions && <SessionsIndicator />}
        {!phone && (
          <IconButton icon={Search} label={t("nav.search")} onClick={() => void navigate("/search")} />
        )}
        {!phone && (
          <Optional
            fallback={
              // The menu's way to the account pages, Sign out among them.
              <Button asChild variant="ghost">
                <Link to="/settings">
                  <Icon icon={UserIcon} />
                  {t("nav.profile")}
                </Link>
              </Button>
            }
          >
            <Suspense fallback={null}>
              <ProfileMenu />
            </Suspense>
          </Optional>
        )}
      </div>
    </header>
  );
}

/** For whoever manages users: how many streams are playing right now, when any are. */
function SessionsIndicator() {
  const { t } = useTranslation();
  const sessions = usePlaybackSessions(true).data ?? [];
  if (sessions.length === 0) return null;
  const label = t("nav.watchingNow", { count: sessions.length });
  return (
    <Tooltip content={label}>
      <Link to="/admin/activity" className={s.sessions}>
        <span className={s.liveDot} aria-hidden="true" />
        <span aria-hidden="true">{sessions.length}</span>
        <span className="visually-hidden">{label}</span>
      </Link>
    </Tooltip>
  );
}

type Tab = { id: ShellTab["icon"]; to: string; icon: LucideIcon; label: string; match?: (path: string) => boolean };

/** The phone tabs (DESIGN.md §5.1). */
function useTabs(): Tab[] {
  const { t } = useTranslation();
  return [
    { id: "home", to: "/", icon: House, label: t("nav.home") },
    { id: "search", to: "/search", icon: Search, label: t("nav.search") },
    { id: "libraries", to: "/libraries", icon: LibraryIcon, label: t("nav.libraries"), match: inLibraries },
    { id: "profile", to: "/settings", icon: UserIcon, label: t("nav.profile"), match: inSettings },
  ];
}

/** Whether the page at `path` is reached through `tab`. */
const underTab = (tab: Tab, path: string) => (tab.match ? tab.match(path) : path === tab.to || (tab.to !== "/" && path.startsWith(`${tab.to}/`)));

/** Whether the page showing is `tab`'s first page as the tab opens it (no query: Search with a query isn't). */
const onFirstPage = (tab: Tab, { pathname, search }: { pathname: string; search: string }) => pathname === tab.to && !search;

/**
 * A tap on a tab: its first page, or the top of that page when it's the one showing. The
 * address is read at the tap: a shell's tap can arrive while a navigation is still rendering.
 */
function useSelectTab() {
  const navigate = useNavigate();
  return (tab: Tab) => {
    if (!onFirstPage(tab, window.location)) void navigate(tab.to);
    else window.scrollTo({ top: 0, behavior: window.matchMedia("(prefers-reduced-motion: reduce)").matches ? "auto" : "smooth" });
  };
}

function TabBar() {
  const { t } = useTranslation();
  const { pathname } = useLocation();
  const tabs = useTabs();
  const select = useSelectTab();
  return (
    <nav className={s.tabbar} aria-label={t("nav.main")}>
      <ul className={s.tabList}>
        {tabs.map((tab) => (
          <li key={tab.id}>
            <Link
              to={tab.to}
              className={s.tab}
              aria-current={underTab(tab, pathname) ? "page" : undefined}
              onClick={(e) => {
                // Already on the tab's first page: the link would open it again.
                if (!onFirstPage(tab, window.location)) return;
                e.preventDefault();
                select(tab);
              }}
            >
              <Icon icon={tab.icon} size="lg" />
              <span className={s.tabLabel}>{tab.label}</span>
            </Link>
          </li>
        ))}
      </ul>
    </nav>
  );
}

/**
 * The tab bar in a shell that draws it itself (`ShellBridge.tabBar`): the shell is told the
 * tabs and which is current, its taps are followed, and the page leaves no room for a bar
 * (`data-shell-tabbar`, tokens.css). Renders nothing.
 */
function ShellTabs({ bar }: { bar: ShellTabBar }) {
  const { pathname } = useLocation();
  const tabs = useTabs();
  const select = useSelectTab();
  const current = tabs.find((tab) => underTab(tab, pathname))?.id ?? null;
  const state = JSON.stringify({ tabs: tabs.map(({ id, label }) => ({ id, label, icon: id })), current });
  useEffect(() => {
    bar.set(JSON.parse(state) as Parameters<ShellTabBar["set"]>[0]);
  }, [bar, state]);
  const onSelect = useEffectEvent((id: string) => {
    const tab = tabs.find((x) => x.id === id);
    if (tab) select(tab);
  });
  useEffect(() => {
    document.documentElement.setAttribute("data-shell-tabbar", "");
    const off = bar.onSelect(onSelect);
    return () => {
      off();
      bar.set(null);
      document.documentElement.removeAttribute("data-shell-tabbar");
    };
  }, [bar]);
  return null;
}

/** The link in <main> that had focus, so Back can put focus back on it (a card, a row link). */
function focusedLink(): string | null {
  const el = document.activeElement;
  return el instanceof HTMLAnchorElement && el.closest("main") ? el.getAttribute("href") : null;
}

/**
 * Scroll restoration (DESIGN.md §5.2): a new page starts at the top; Back/Forward returns to
 * where you were, with focus back on the link you left from (DESIGN.md §12.4: a remote user
 * lands on the card they opened). Content may still be loading, so the restore retries for up
 * to a second.
 * A page rewriting its own query string in place (search boxes, filters: a REPLACE on the same
 * path) isn't a new page: scroll and focus stay where they are, or typing in a search field
 * would lose focus after every keystroke. Neither is the entry an open dialog adds to the same
 * address (`useBackToClose`): a dialog that closes gives focus back itself.
 */
function useScrollRestoration() {
  const location = useLocation();
  const type = useNavigationType();
  const last = useRef<{ pathname: string; address: string; overlay: boolean } | null>(null);

  useEffect(() => {
    if ("scrollRestoration" in history) history.scrollRestoration = "manual";
  }, []);

  useEffect(() => {
    const key = `scroll:${location.key}`;
    let frame = 0;
    const { pathname } = location;
    const address = pathname + location.search + location.hash;
    const overlay = Boolean((location.state as { overlay?: number } | null)?.overlay);
    const from = last.current;
    last.current = { pathname, address, overlay };
    const rewrote = type === NavigationType.Replace && pathname === from?.pathname;
    const overlayOnly = type === NavigationType.Pop && address === from?.address && (overlay || from.overlay);
    if (rewrote || overlayOnly) {
      // The same page as before; leave scroll and focus alone.
    } else if (type === NavigationType.Pop) {
      const target = Number(sessionStorage.getItem(key) ?? 0);
      const href = sessionStorage.getItem(`focus:${location.key}`);
      const started = performance.now();
      let scrolled = false;
      const attempt = () => {
        if (!scrolled) window.scrollTo(0, target);
        scrolled ||= Math.abs(window.scrollY - target) <= 2;
        const link = href ? Array.from(document.querySelectorAll<HTMLAnchorElement>("main a[href]")).find((a) => a.getAttribute("href") === href && a.tabIndex >= 0) : undefined;
        if (link && scrolled) link.focus({ preventScroll: true });
        if ((!scrolled || (href && !link)) && performance.now() - started < 1000) frame = requestAnimationFrame(attempt);
      };
      attempt();
    } else if (!overlay) {
      window.scrollTo(0, 0);
      document.getElementById("main")?.focus({ preventScroll: true });
    }
    let timer = 0;
    // The last position seen while this entry was current. The cleanup runs after the next
    // page has rendered, when the browser may already have clamped `scrollY` to a shorter
    // document, so `window.scrollY` there would be wrong.
    let scrollY = window.scrollY;
    let lastFocus = focusedLink();
    const onFocus = () => {
      lastFocus = focusedLink() ?? lastFocus;
    };
    document.addEventListener("focusin", onFocus);
    const save = () => {
      scrollY = window.scrollY;
      window.clearTimeout(timer);
      timer = window.setTimeout(() => sessionStorage.setItem(key, String(scrollY)), 100);
    };
    window.addEventListener("scroll", save, { passive: true });
    return () => {
      cancelAnimationFrame(frame);
      window.clearTimeout(timer);
      window.removeEventListener("scroll", save);
      document.removeEventListener("focusin", onFocus);
      sessionStorage.setItem(key, String(scrollY));
      if (lastFocus) sessionStorage.setItem(`focus:${location.key}`, lastFocus);
    };
  }, [location, type]);
}