import type { ItemSummary } from "@truckbed/api-client";
import {
  Activity,
  Film,
  FolderSync,
  House,
  Keyboard,
  Library as LibraryIcon,
  ListVideo,
  LogOut,
  Puzzle,
  RefreshCw,
  RotateCw,
  Search,
  Server,
  Settings,
  SlidersHorizontal,
  Tv,
  type LucideIcon,
} from "lucide-react";
import { Dialog as D } from "radix-ui";
import { useEffect, useId, useState, type KeyboardEvent } from "react";
import { useTranslation } from "react-i18next";
import { useNavigate } from "react-router";
import { usePluginPages } from "@/api/extensions";
import { usePlugins } from "@/api/plugins";
import { useLibraries, useLibraryMutations, useLogout, useQuickSearch, useSettings } from "@/api/queries";
import { cx } from "@/lib/cx";
import { errorText } from "@/lib/errors";
import { episodeLabel, joinMeta } from "@/lib/format";
import { GO_KEYS, openOverlay } from "@/lib/globalShortcuts";
import { returnsFocus } from "@/lib/returnFocus";
import { useAccess, useFileDetails, usePlaylistsOn } from "@/lib/session";
import { canRestart, myEntries, myPages, serverEntries, serverPages } from "@/lib/settingsEntries";
import { matches } from "@/lib/settingsSchema";
import { useShortcutsEnabled } from "@/lib/shortcuts";
import { useBackToClose } from "@/lib/useBackToClose";
import shared from "@/styles/shared.module.css";
import s from "./CommandPalette.module.css";
import { Icon } from "./Icon";
import { usePortalContainer } from "./portal";
import { toast } from "./Toast";

type Group = "recent" | "titles" | "goTo" | "actions" | "settings";

type Command = {
  id: string;
  label: string;
  /** A second, quieter line (where a setting lives, a title's year). */
  hint?: string;
  icon: LucideIcon;
  /** Shortcut, shown right-aligned in mono. */
  keys?: string;
  /** Words that also find it. */
  terms?: string[];
  /** Navigates here… */
  to?: string;
  /** …or does this. */
  action?: () => void;
};

type Remembered = { id: string; label: string; hint?: string; to?: string; kind?: ItemSummary["kind"] };

const RECENT_KEY = "truckbed.palette.recent";
const RECENT_MAX = 5;
/** Matches per group while searching, so one group can't push the others off the list. */
const GROUP_MAX = 6;

function loadRecent(): Remembered[] {
  try {
    const list = JSON.parse(localStorage.getItem(RECENT_KEY) ?? "[]") as Remembered[];
    return Array.isArray(list) ? list.slice(0, RECENT_MAX) : [];
  } catch {
    return [];
  }
}

function remember(c: Command, kind?: ItemSummary["kind"]) {
  const entry: Remembered = { id: c.id, label: c.label, hint: c.hint, to: c.to, kind };
  const next = [entry, ...loadRecent().filter((r) => r.id !== c.id)].slice(0, RECENT_MAX);
  try {
    localStorage.setItem(RECENT_KEY, JSON.stringify(next));
  } catch {
    // Private mode or a full quota: the palette just won't remember.
  }
}

const titleIcon = (kind?: ItemSummary["kind"]) => (kind === "movie" ? Film : Tv);

/**
 * The command palette (DESIGN.md §10, `Ctrl/⌘+K`): titles, pages, settings and actions in one
 * list, with each one's shortcut beside it and recent choices first. Arrow keys move, Enter
 * chooses, Esc or browser Back closes (§5.2) and focus goes back to where it was. A lazy chunk:
 * nobody pays for it until they open it.
 */
export default function CommandPalette({ onClose }: { onClose: () => void }) {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const container = usePortalContainer();
  const can = useAccess();
  const fileDetails = useFileDetails();
  const playlists = usePlaylistsOn();
  const pluginPages = usePluginPages();
  const singleKeys = useShortcutsEnabled();
  const libraries = useLibraries().data ?? [];
  const settings = useSettings();
  const plugins = usePlugins(can("manage_plugins"));
  const { scan, scanAll, refreshAll } = useLibraryMutations();
  const logout = useLogout();
  const [query, setQuery] = useState("");
  const [debounced, setDebounced] = useState("");
  const [active, setActive] = useState(0);
  const [recent] = useState(loadRecent);
  const titles = useQuickSearch(debounced);
  const listId = useId();
  useBackToClose(true, onClose);

  useEffect(() => {
    const timer = window.setTimeout(() => setDebounced(query.trim()), 200);
    return () => window.clearTimeout(timer);
  }, [query]);

  const key = (k: string) => (singleKeys ? k : undefined);
  const goKey = (to: string) => key(`G ${Object.keys(GO_KEYS).find((k) => GO_KEYS[k] === to)?.toUpperCase()}`);
  const toastResult = (promise: Promise<unknown>, done: string) =>
    promise.then(
      () => toast({ title: done }),
      (e: unknown) => toast({ title: errorText(e), tone: "error" }),
    );

  const server = serverPages(t, settings.data, can);
  const goTo: Command[] = [
    { id: "go:home", label: t("nav.home"), icon: House, to: "/", keys: goKey("/") },
    { id: "go:search", label: t("nav.search"), icon: Search, to: "/search", keys: key("/") },
    { id: "go:libraries", label: t("nav.libraries"), icon: LibraryIcon, to: "/libraries", keys: goKey("/libraries") },
    ...libraries.map((l) => ({ id: `go:library:${l.id}`, label: l.name, hint: t("nav.libraries"), icon: l.kind === "movies" ? Film : Tv, to: `/library/${l.id}` })),
    ...(playlists ? [{ id: "go:playlists", label: t("nav.playlists"), icon: ListVideo, to: "/playlists" }] : []),
    ...pluginPages.map((p) => ({ id: `go:plugin-page:${p.pluginId}:${p.pageId}`, label: p.title, hint: p.pluginName, icon: Puzzle, to: p.to })),
    { id: "go:settings", label: t("nav.mySettings"), icon: Settings, to: "/settings", keys: goKey("/settings") },
    ...myPages(t).map((p) => ({ id: `go:settings:${p.id}`, label: p.label, hint: t("nav.mySettings"), icon: Settings, to: `/settings/${p.id}` })),
    // The Server pages this user's role opens (none for a role that manages nothing).
    ...server.map((p) => ({
      id: `go:admin:${p.id}`,
      label: p.label,
      hint: t("nav.serverSettings"),
      icon: p.id === "activity" ? Activity : Server,
      to: `/admin/${p.id}`,
    })),
    ...(plugins.data?.plugins ?? []).map((p) => ({ id: `go:plugin:${p.id}`, label: p.name, hint: t("server.plugins"), icon: Puzzle, to: `/admin/plugins/${encodeURIComponent(p.id)}` })),
  ];

  const actions: Command[] = [
    { id: "do:shortcuts", label: t("palette.shortcuts"), icon: Keyboard, keys: key("?"), action: () => openOverlay("shortcuts") },
    ...(can("manage_libraries")
      ? [
          {
            id: "do:scan-all",
            label: t("palette.scanAll"),
            icon: FolderSync,
            action: () => void toastResult(scanAll.mutateAsync(), t("palette.scanQueued")),
          },
          ...libraries.map((l) => ({
            id: `do:scan:${l.id}`,
            label: t("palette.scanLibrary", { library: l.name }),
            icon: FolderSync,
            action: () => void toastResult(scan.mutateAsync({ id: l.id, refreshMetadata: false }), t("palette.scanQueued")),
          })),
          {
            id: "do:refresh-all",
            label: t("palette.refreshAll"),
            icon: RefreshCw,
            action: () => void toastResult(refreshAll.mutateAsync(), t("refresh.started")),
          },
        ]
      : []),
    // Restarting interrupts playback: it goes through About's confirmation.
    ...(canRestart(settings.data, can) ? [{ id: "do:restart", label: t("palette.restart"), icon: RotateCw, to: "/admin/about?field=restart" }] : []),
    { id: "do:signout", label: t("profile.signOut"), icon: LogOut, action: () => logout.mutate() },
  ];

  const settingCommands: Command[] = [
    ...myEntries(t, fileDetails).map((e) => ({
      id: `set:me:${e.id}`,
      label: e.title,
      hint: t("palette.settingIn", { area: t("nav.mySettings"), page: myPages(t).find((p) => p.id === e.page)?.label ?? e.page }),
      icon: SlidersHorizontal,
      terms: [e.description ?? "", ...(e.terms ?? [])],
      to: `/settings/${e.page}?field=${encodeURIComponent(e.id)}`,
    })),
    ...serverEntries(t, settings.data, can).map((e) => ({
      id: `set:server:${e.id}`,
      label: e.title,
      hint: t("palette.settingIn", { area: t("nav.server"), page: server.find((p) => p.id === e.page)?.label ?? e.page }),
      icon: SlidersHorizontal,
      terms: [e.description ?? "", ...(e.terms ?? [])],
      to: `/admin/${e.page}?field=${encodeURIComponent(e.id)}`,
    })),
  ];

  const kindLabel: Record<ItemSummary["kind"], string> = {
    movie: t("palette.movie"),
    series: t("palette.series"),
    season: t("palette.season"),
    episode: t("palette.episode"),
  };
  const titleCommands: Command[] = (debounced ? (titles.data ?? []) : []).map((item) => ({
    id: `item:${item.id}`,
    label: item.title,
    hint: joinMeta([kindLabel[item.kind], item.kind === "episode" ? episodeLabel(null, item.indexNumber, item.indexNumberEnd) : item.year]),
    icon: titleIcon(item.kind),
    to: `/item/${item.id}`,
  }));
  const kinds = new Map((titles.data ?? []).map((i) => [`item:${i.id}`, i.kind]));

  // Recent choices: the live command when it still exists (labels follow renames), else the
  // title that was remembered. Anything else that isn't on offer any more (a Server page the
  // role lost, or another account's in the same browser) is left out.
  const everything = [...goTo, ...actions, ...settingCommands];
  const recentCommands: Command[] = recent
    .map((r) => everything.find((c) => c.id === r.id) ?? (r.to && r.id.startsWith("item:") ? { id: r.id, label: r.label, hint: r.hint, to: r.to, icon: titleIcon(r.kind) } : null))
    .filter((c): c is Command => c !== null);

  const q = query.trim();
  const hit = (c: Command) => matches(q, [c.label, c.hint, ...(c.terms ?? [])]);
  const groups: { id: Group; label: string; items: Command[] }[] = q
    ? [
        { id: "recent" as const, label: t("palette.recent"), items: recentCommands.filter(hit) },
        { id: "titles" as const, label: t("palette.titles"), items: titleCommands },
        { id: "goTo" as const, label: t("palette.goTo"), items: goTo.filter(hit) },
        { id: "actions" as const, label: t("palette.actions"), items: actions.filter(hit) },
        { id: "settings" as const, label: t("palette.settings"), items: settingCommands.filter(hit) },
      ]
    : [
        { id: "recent" as const, label: t("palette.recent"), items: recentCommands },
        { id: "goTo" as const, label: t("palette.goTo"), items: goTo.filter((c) => !c.id.startsWith("go:settings:") && !c.id.startsWith("go:admin:")) },
        { id: "actions" as const, label: t("palette.actions"), items: actions },
      ];
  // A command shows once: under Recent when it's there.
  const shownRecent = new Set(groups[0]!.items.map((c) => c.id));
  const visible = groups
    .map((g) => ({ ...g, items: (g.id === "recent" ? g.items : g.items.filter((c) => !shownRecent.has(c.id))).slice(0, q ? GROUP_MAX : undefined) }))
    .filter((g) => g.items.length > 0);
  const flat = visible.flatMap((g) => g.items);
  const current = Math.min(active, Math.max(0, flat.length - 1));
  const optionId = (i: number) => `${listId}-${i}`;
  const searchingTitles = Boolean(q) && (debounced !== q || titles.isFetching) && titleCommands.length === 0;

  useEffect(() => {
    document.getElementById(optionId(current))?.scrollIntoView({ block: "nearest" });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [current]);

  const run = (c: Command) => {
    remember(c, kinds.get(c.id));
    if (c.to) {
      // Take the place of the palette's own history entry, so Back returns to where it was
      // opened rather than to a closed palette.
      void navigate(c.to, { replace: true });
      onClose();
    } else {
      onClose();
      c.action?.();
    }
  };

  const onKeyDown = (e: KeyboardEvent) => {
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      if (flat.length) setActive((current + (e.key === "ArrowDown" ? 1 : flat.length - 1)) % flat.length);
    } else if (e.key === "Enter" && flat[current]) {
      e.preventDefault();
      run(flat[current]);
    }
  };

  let index = -1;
  return (
    <D.Root open onOpenChange={(open) => !open && onClose()}>
      <D.Portal container={container}>
        <D.Overlay className={s.overlay} />
        <D.Content className={s.content} aria-describedby={undefined} {...returnsFocus}>
          <D.Title className="visually-hidden">{t("palette.title")}</D.Title>
          <div className={s.inputRow}>
            <Icon icon={Search} size="md" className={s.inputIcon} />
            <input
              className={s.input}
              role="combobox"
              aria-label={t("palette.label")}
              aria-expanded="true"
              aria-controls={listId}
              aria-autocomplete="list"
              aria-activedescendant={flat.length ? optionId(current) : undefined}
              placeholder={t("palette.placeholder")}
              value={query}
              maxLength={200}
              spellCheck={false}
              autoComplete="off"
              onChange={(e) => {
                setQuery(e.target.value);
                setActive(0);
              }}
              onKeyDown={onKeyDown}
            />
          </div>
          <div className={s.scroller}>
            <ul id={listId} role="listbox" aria-label={t("palette.title")} className={s.list}>
              {visible.map((g) => (
                <li key={g.id} role="presentation">
                  <div className={s.groupLabel} id={`${listId}-${g.id}`} aria-hidden="true">
                    {g.label}
                  </div>
                  <ul role="group" aria-labelledby={`${listId}-${g.id}`} className={s.list}>
                    {g.items.map((c) => {
                      index += 1;
                      const i = index;
                      return (
                        // Keyboard use goes through the input (aria-activedescendant); these
                        // handle the pointer.
                        // eslint-disable-next-line jsx-a11y/click-events-have-key-events
                        <li
                          key={c.id}
                          id={optionId(i)}
                          role="option"
                          tabIndex={-1}
                          aria-selected={i === current}
                          className={cx(s.option, shared.fingertip, i === current && s.active)}
                          onMouseMove={() => i !== current && setActive(i)}
                          onClick={() => run(c)}
                        >
                          <Icon icon={c.icon} size="sm" className={s.optionIcon} />
                          <span className={s.text}>
                            <span className={s.label}>{c.label}</span>
                            {c.hint && <span className={s.hint}>{c.hint}</span>}
                          </span>
                          {c.keys && <kbd className={s.keys}>{c.keys}</kbd>}
                        </li>
                      );
                    })}
                  </ul>
                </li>
              ))}
            </ul>
            {searchingTitles && <p className={s.status}>{t("palette.searching")}</p>}
            <p className={cx(s.status, shared.live)} role="status">
              {q && flat.length === 0 && !searchingTitles ? t("palette.noResults", { query: q }) : ""}
            </p>
          </div>
          <p className={s.footer} aria-hidden="true">
            {t("palette.hint")}
          </p>
        </D.Content>
      </D.Portal>
    </D.Root>
  );
}
