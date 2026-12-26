import type { ItemSummary } from "@truckbed/api-client";
import { Check, Ellipsis, Play } from "lucide-react";
import { lazy, useContext, useRef, useState, type KeyboardEvent, type MouseEvent, type PointerEvent } from "react";
import { useTranslation } from "react-i18next";
import { Link, useNavigate } from "react-router";
import { usePreferences, useRefreshItem } from "@/api/queries";
import { i18n } from "@/i18n";
import { cx } from "@/lib/cx";
import { errorText } from "@/lib/errors";
import { episodeLabel, formatRemaining, formatRuntime, hdrLabel, joinMeta, resolutionName } from "@/lib/format";
import { useCan, useFileDetails, usePlaylistsOn } from "@/lib/session";
import { settle } from "@/lib/settle";
import { useShortcutsEnabled } from "@/lib/shortcuts";
import { SelectionContext, useIsSelected, useSelecting } from "@/lib/selection";
import { isTv } from "@/lib/tv";
import { isWatched, useWatchedToggle } from "@/lib/useWatchedToggle";
import { Artwork, type ArtShape } from "./Artwork";
import { Icon } from "./Icon";
import shared from "@/styles/shared.module.css";
import s from "./MediaCard.module.css";
import { Menu, MenuItem, MenuNote, MenuSeparator } from "./Menu";
import { PlayLink, usePlayOff } from "./PlayLink";
import { Requested } from "./Requested";
import { toast } from "./Toast";

// The add-to-playlist picker loads when a menu opens it.
const AddToPlaylist = lazy(() => import("./AddToPlaylist"));

/** Fraction watched, for the progress bar (0 when unstarted or finished). */
export function progressOf(item: Pick<ItemSummary, "userData" | "runtimeMs">): number {
  const { positionMs, played } = item.userData;
  if (played || !positionMs || !item.runtimeMs) return 0;
  return Math.min(1, positionMs / item.runtimeMs);
}

/** 3px accent bar along the artwork's bottom edge (DESIGN.md §6.2). */
export function ProgressBar({ value }: { value: number }) {
  const { t } = useTranslation();
  if (value <= 0) return null;
  return (
    <span
      className={s.progress}
      role="progressbar"
      aria-label={t("media.progress")}
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={Math.round(value * 100)}
    >
      <span className={s.progressFill} style={{ transform: `scaleX(${value})` }} />
    </span>
  );
}

/** Watched check, or the unplayed count for a series/season (top right). */
function WatchOverlay({ item }: { item: ItemSummary }) {
  const { t } = useTranslation();
  if (item.kind === "series" || item.kind === "season") {
    if (item.unplayedCount > 0)
      return (
        <span className={s.count}>
          <span aria-hidden="true">{item.unplayedCount}</span>
          <span className="visually-hidden">{t("media.unwatched", { count: item.unplayedCount })}</span>
        </span>
      );
    if (item.childCount === 0) return null;
  } else if (!item.userData.played) return null;
  return (
    <span className={s.check}>
      <Icon icon={Check} size="sm" />
      <span className="visually-hidden">{t("media.watched")}</span>
    </span>
  );
}

/** Optional 4K / HDR badges, bottom left (DESIGN.md §6.2: only when the user enables them and their role shows file details). */
function TechBadges({ item }: { item: ItemSummary }) {
  const { media } = item;
  const res = media.resolution === "uhd" ? resolutionName("uhd") : null;
  const hdr = media.hdr ? hdrLabel(media.hdr) : null;
  if (!res && !hdr) return null;
  return (
    <span className={s.badges} aria-hidden="true">
      {res && <span className={s.badge}>{res}</span>}
      {hdr && <span className={s.badge}>{hdr}</span>}
    </span>
  );
}

/** The secondary line under a card: year, or "S2 · E5", or a season's episode count. */
function cardSubtitle(item: ItemSummary): string {
  if (item.kind === "episode") return episodeLabel(null, item.indexNumber, item.indexNumberEnd);
  if (item.kind === "season") return item.childCount ? i18n.t("media.episodes", { count: item.childCount }) : "";
  return item.year ? String(item.year) : "";
}

const playable = (item: ItemSummary) => item.kind === "movie" || item.kind === "episode";
const resumable = (item: ItemSummary) => playable(item) && item.userData.positionMs > 0 && !item.userData.played;

/** Where Play goes: resume where you left off, or from the start. */
export function playUrl(item: ItemSummary) {
  return resumable(item) ? `/play/${item.id}` : `/play/${item.id}?t=0`;
}

/** Long-press on touch opens the card menu (DESIGN.md §6.2). */
const LONG_PRESS_MS = 500;
/** Holding a remote's OK opens it too (10-foot mode, DESIGN.md §12.4). */
const LONG_OK_MS = 600;

/**
 * A media card (DESIGN.md §6.2): artwork, then the title on one line (full title in a
 * tooltip) and one secondary line. Overlays: watched/unplayed (top right), progress, and
 * optional 4K/HDR badges. Hover or focus scales it and shows Play (center) and ⋯ (top
 * right). Touch: tap opens, long-press opens the menu. Keys on a focused card: `W` toggles
 * watched; `.`, the context-menu key or Shift+F10 open the menu (§6.2).
 *
 * Inside a selectable list (`SelectionContext`), `X`, the corner checkbox or the menu's
 * "Select" pick the card; while anything is selected, clicking (Shift: a range), tapping or
 * Enter selects instead of opening (§10 multi-select).
 */
export function MediaCard({
  item,
  shape = "poster",
  width,
  to,
  subtitle,
  playOnOpen,
  index,
}: {
  item: ItemSummary;
  shape?: ArtShape;
  /** Rendered width in CSS px, for the image request. */
  width: number;
  to?: string;
  subtitle?: string;
  /** The card itself starts playback ("Continue watching"). */
  playOnOpen?: boolean;
  /** Position in a selectable list (Shift+click ranges). */
  index?: number;
}) {
  const prefs = usePreferences().data;
  const fileDetails = useFileDetails();
  const [menuOpen, setMenuOpen] = useState(false);
  const [adding, setAdding] = useState(false);
  const press = useRef<number | null>(null);
  const linkRef = useRef<HTMLAnchorElement>(null);
  // Holding OK: a timer while it's down, or "done" once the menu opened (swallow the release).
  const ok = useRef<number | "done" | null>(null);
  const toggleWatched = useWatchedToggle(item);
  const shortcuts = useShortcutsEnabled();
  const sub = subtitle ?? cardSubtitle(item);
  const imageKind = shape === "poster" ? "poster" : item.kind === "episode" ? "thumb" : "backdrop";
  const href = to ?? (playOnOpen ? playUrl(item) : `/item/${item.id}`);
  const playOff = usePlayOff();
  /** The card itself plays, and can't right now. */
  const off = playOnOpen ? playOff : undefined;
  const list = useContext(SelectionContext);
  const sel = list?.selection ?? null;
  const selecting = useSelecting(sel);
  const selected = useIsSelected(sel, item.id);
  const { t } = useTranslation();
  const label = joinMeta([item.title, sub, selected ? t("select.selected") : null]);
  const toggleSelected = (range = false) => {
    if (!list) return;
    if (range && index !== undefined) list.selection.extend(index, list.idAt);
    else list.selection.toggle(item.id, index);
  };

  const onClick = (e: MouseEvent) => {
    if (!list || !(selecting || e.shiftKey)) {
      if (off) e.preventDefault();
      return;
    }
    e.preventDefault();
    toggleSelected(e.shiftKey && selecting);
  };

  const onKeyDown = (e: KeyboardEvent) => {
    if (e.altKey || e.ctrlKey || e.metaKey) return;
    if (e.key === "Enter" && !selecting && isTv()) {
      // A remote has no right click: holding OK opens the menu, a press opens the card (on
      // release).
      e.preventDefault();
      // (A release after the menu opened went to the menu, so "done" is stale by now.)
      if (e.repeat || typeof ok.current === "number") return;
      ok.current = window.setTimeout(() => {
        ok.current = "done";
        setMenuOpen(true);
      }, LONG_OK_MS);
    } else if (list && shortcuts && (e.key === "x" || e.key === "X")) {
      e.preventDefault();
      toggleSelected(e.shiftKey);
    } else if (list && selecting && (e.key === "Enter" || e.key === " ")) {
      e.preventDefault();
      toggleSelected(e.shiftKey);
    } else if (shortcuts && (e.key === "w" || e.key === "W")) {
      e.preventDefault();
      toggleWatched();
    } else if (e.key === "ContextMenu" || (e.shiftKey && e.key === "F10") || (shortcuts && e.key === ".")) {
      e.preventDefault();
      setMenuOpen(true);
    }
  };
  const onKeyUp = (e: KeyboardEvent<HTMLAnchorElement>) => {
    if (e.key !== "Enter" || ok.current === null) return;
    const opened = ok.current === "done";
    if (!opened) window.clearTimeout(ok.current as number);
    ok.current = null;
    if (!opened) e.currentTarget.click();
  };
  const cancelPress = () => {
    if (press.current !== null) window.clearTimeout(press.current);
    press.current = null;
  };
  const onPointerDown = (e: PointerEvent) => {
    if (e.pointerType !== "touch") return;
    cancelPress();
    press.current = window.setTimeout(() => {
      press.current = null;
      setMenuOpen(true);
    }, LONG_PRESS_MS);
  };

  return (
    <>
      <div
        className={cx(s.card, menuOpen && s.active, selecting && s.selecting, selected && s.selected)}
        onContextMenu={(e) => {
          e.preventDefault();
          setMenuOpen(true);
        }}
        onPointerDown={onPointerDown}
        onPointerUp={cancelPress}
        onPointerCancel={cancelPress}
        onPointerLeave={cancelPress}
      >
        <div className={s.media}>
          {/* The name comes from the content (title, subtitle, then the watched state), so
              voice-control users can say what they see. */}
          <Link
            to={href}
            className={s.link}
            title={off ?? item.title}
            aria-disabled={off ? true : undefined}
            onClick={onClick}
            onKeyDown={onKeyDown}
            onKeyUp={onKeyUp}
            onBlur={() => {
              if (typeof ok.current === "number") window.clearTimeout(ok.current);
              ok.current = null;
            }}
            ref={linkRef}
            aria-keyshortcuts={shortcuts ? (list ? "W X . Shift+F10" : "W . Shift+F10") : "Shift+F10"}
          >
            <span className="visually-hidden">{label}</span>
            <span className={s.art} aria-hidden="true">
              <Artwork item={item} kind={imageKind} shape={shape} width={width} />
            </span>
            <WatchOverlay item={item} />
            {prefs?.showTechBadges && fileDetails && <TechBadges item={item} />}
            <ProgressBar value={progressOf(item)} />
          </Link>
          {playable(item) && !playOnOpen && !selecting && <PlayButton item={item} />}
          {list && (
            // A pointer shortcut: keyboards use X, touch and remotes the menu's "Select".
            <button
              type="button"
              role="checkbox"
              aria-checked={selected}
              aria-hidden="true"
              tabIndex={-1}
              className={s.selectBox}
              title={t("select.selectTitle", { title: item.title })}
              onClick={(e) => {
                e.preventDefault();
                toggleSelected(e.shiftKey);
              }}
            >
              {selected && <Icon icon={Check} size="sm" />}
            </button>
          )}
          {playOnOpen && (
            <span className={s.playHint} aria-hidden="true">
              <Icon icon={Play} size="lg" />
            </span>
          )}
          <CardMenu
            item={item}
            open={menuOpen}
            onOpenChange={setMenuOpen}
            onToggleWatched={toggleWatched}
            onSelect={list ? () => toggleSelected() : undefined}
            onAddToPlaylist={() => setAdding(true)}
            selected={selected}
            focusOnClose={() => linkRef.current}
          />
        </div>
        <Link to={href} className={s.caption} tabIndex={-1} aria-hidden="true" onClick={onClick}>
          <span className={s.title}>{item.title}</span>
          <span className={s.sub}>{sub || "\u00a0"}</span>
        </Link>
      </div>
      {/* Outside the card: its long-press and right-click mustn't reach into the dialog. */}
      {adding && (
        <Requested onGone={() => setAdding(false)}>
          <AddToPlaylist itemIds={[item.id]} title={item.title} onClose={() => setAdding(false)} />
        </Requested>
      )}
    </>
  );
}

function PlayButton({ item }: { item: ItemSummary }) {
  const { t } = useTranslation();
  return (
    // A pointer shortcut only: keyboard and screen-reader users get Play from the menu.
    <PlayLink to={playUrl(item)} className={s.play} tabIndex={-1} aria-hidden="true" title={t("item.playTitle", { title: item.title })}>
      <Icon icon={Play} size="lg" />
    </PlayLink>
  );
}

function CardMenu({
  item,
  open,
  onOpenChange,
  onToggleWatched,
  onSelect,
  onAddToPlaylist,
  selected,
  focusOnClose,
}: {
  item: ItemSummary;
  open: boolean;
  onOpenChange: (open: boolean) => void;
  onToggleWatched: () => void;
  /** Selectable lists: pick (or drop) this card for a bulk action. */
  onSelect?: () => void;
  onAddToPlaylist: () => void;
  selected: boolean;
  focusOnClose: () => HTMLElement | null;
}) {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const refreshes = useCan("manage_libraries");
  const playlists = usePlaylistsOn();
  const refresh = useRefreshItem();
  const playOff = usePlayOff();
  const label = t("media.menuFor", { title: item.title });
  return (
    <Menu
      open={open}
      onOpenChange={onOpenChange}
      label={label}
      focusOnClose={focusOnClose}
      trigger={
        <button type="button" className={cx(s.more, shared.fingertip)} tabIndex={-1} aria-label={label}>
          <Icon icon={Ellipsis} size="sm" />
        </button>
      }
    >
      {playable(item) && playOff && <MenuNote>{playOff}</MenuNote>}
      {playable(item) && (
        <MenuItem disabled={Boolean(playOff)} onSelect={() => void navigate(playUrl(item))}>{resumable(item) ? t("item.resume") : t("item.play")}</MenuItem>
      )}
      {resumable(item) && <MenuItem disabled={Boolean(playOff)} onSelect={() => void navigate(`/play/${item.id}?t=0`)}>{t("item.fromBeginning")}</MenuItem>}
      <MenuItem onSelect={onToggleWatched} shortcut="W">
        {isWatched(item) ? t("item.markUnwatched") : t("item.markWatched")}
      </MenuItem>
      {onSelect && (
        <MenuItem onSelect={onSelect} shortcut="X">
          {selected ? t("select.unselect") : t("select.select")}
        </MenuItem>
      )}
      {playlists && <MenuItem onSelect={onAddToPlaylist}>{t("playlists.add")}</MenuItem>}
      <MenuItem onSelect={() => void navigate(`/item/${item.id}`)}>{t("media.details")}</MenuItem>
      {item.kind === "episode" && item.parentId != null && (
        <MenuItem onSelect={() => void navigate(`/item/${item.parentId}`)}>{t("media.goToSeason")}</MenuItem>
      )}
      {refreshes && (
        <>
          <MenuSeparator />
          <MenuItem
            onSelect={() =>
              settle(
                refresh.mutateAsync(item.id),
                () => toast({ title: t("item.refreshQueued") }),
                (e) => toast({ title: errorText(e), tone: "error" }),
              )
            }
          >
            {t("item.refreshMetadata")}
          </MenuItem>
        </>
      )}
    </Menu>
  );
}

/** "Continue watching" card: 16:9, resumes directly, shows time left. */
export function ResumeCard({ item, width }: { item: ItemSummary; width: number }) {
  const left = item.runtimeMs ? formatRemaining(item.runtimeMs - item.userData.positionMs) : "";
  const sub =
    item.kind === "episode"
      ? joinMeta([episodeLabel(null, item.indexNumber, item.indexNumberEnd), left])
      : joinMeta([item.year, left || formatRuntime(item.runtimeMs)]);
  return <MediaCard item={item} shape="landscape" width={width} subtitle={sub} playOnOpen />;
}