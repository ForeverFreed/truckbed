import type { PlaylistDetail, PlaylistEntry } from "@truckbed/api-client";
import { Ellipsis, Play } from "lucide-react";
import { useState, type KeyboardEvent } from "react";
import { useTranslation } from "react-i18next";
import { Link, useNavigate } from "react-router";
import { isApiError } from "@/api/client";
import { MAX_PLAYLIST_NAME, useDeletePlaylist, usePlaylist, usePlaylistEntries, useRenamePlaylist } from "@/api/playlists";
import { Artwork } from "@/components/Artwork";
import { Button, IconButton } from "@/components/Button";
import { ConfirmDialog } from "@/components/Dialog";
import { FormError } from "@/components/Field";
import { Icon } from "@/components/Icon";
import { playUrl, ProgressBar, progressOf } from "@/components/MediaCard";
import { Menu, MenuItem, MenuNote, MenuSeparator } from "@/components/Menu";
import { NameDialog } from "@/components/NameDialog";
import { Page } from "@/components/Page";
import { PlayLink, usePlayOff } from "@/components/PlayLink";
import { Delayed, SkeletonText } from "@/components/Skeleton";
import { EmptyState, ErrorState, NotFound } from "@/components/States";
import { toast } from "@/components/Toast";
import { moved, VirtualList, type RowDrag } from "@/components/VirtualList";
import { errorText } from "@/lib/errors";
import { episodeLabel, formatRuntime, joinMeta } from "@/lib/format";
import { settle } from "@/lib/settle";
import { isWatched } from "@/lib/useWatchedToggle";
import shared from "@/styles/shared.module.css";
import s from "./Playlist.module.css";

/** Where playing from an entry goes: the title, carrying the playlist as the player's queue. */
function queueUrl(entry: PlaylistEntry, playlistId: number): string {
  const url = playUrl(entry.item);
  return `${url}${url.includes("?") ? "&" : "?"}playlist=${playlistId}`;
}

/** An entry's full name: "Series · S1 · E4 · Title" for an episode, the title for a movie. */
function entryName(entry: PlaylistEntry): string {
  const { item } = entry;
  if (item.kind !== "episode") return item.title;
  return joinMeta([entry.seriesTitle, episodeLabel(entry.seasonNumber, item.indexNumber, item.indexNumberEnd), item.title]);
}

/**
 * One playlist (docs/decisions.md#playlists): its titles in playing order. Play starts at the
 * first, an entry's picture at that entry, and the player carries on down the list. Entries
 * move by dragging their handle, from their menu (Move up, Move down) or with Alt+↑/↓, and go
 * with Remove (Undo puts them back where they were).
 */
export default function Playlist({ id }: { id: number }) {
  const { t } = useTranslation();
  const playlist = usePlaylist(id);
  if (playlist.error && !playlist.data)
    return isApiError(playlist.error, 404) ? (
      <NotFound title={t("playlists.notFoundTitle")} body={t("playlists.notFoundBody")} />
    ) : (
      <ErrorState error={playlist.error} onRetry={() => void playlist.refetch()} page />
    );
  if (!playlist.data)
    return (
      <Page title={t("playlists.title")} crumbs={[{ to: "/playlists", label: t("playlists.title") }]}>
        <Delayed>
          <SkeletonText lines={6} />
        </Delayed>
      </Page>
    );
  return <PlaylistView detail={playlist.data} />;
}

function PlaylistView({ detail }: { detail: PlaylistDetail }) {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const { playlist, entries } = detail;
  const writes = usePlaylistEntries(playlist.id);
  const rename = useRenamePlaylist();
  const remove = useDeletePlaylist();
  const [renaming, setRenaming] = useState(false);
  const [deleting, setDeleting] = useState(false);
  /** What the last move did, for screen readers (an always-mounted live region). */
  const [announced, setAnnounced] = useState("");
  const failed = (e: unknown) => toast({ title: errorText(e), tone: "error" });

  const move = (from: number, to: number) => {
    const entry = entries[from];
    if (!entry || to < 0 || to >= entries.length || to === from) return;
    const next = moved(entries, from, to);
    // The server places it before the entry that follows it now, or at the end.
    const before = next[to + 1]?.item.id ?? null;
    settle(writes.move.mutateAsync({ itemId: entry.item.id, before, entries: next }), () => {}, failed);
    setAnnounced(t("playlists.movedTo", { title: entryName(entry), position: to + 1, total: entries.length }));
  };

  const removeAt = (index: number) => {
    const entry = entries[index];
    if (!entry) return;
    const before = entries[index + 1]?.item.id ?? null;
    settle(
      writes.remove.mutateAsync(entry.item.id),
      () =>
        toast({
          title: t("playlists.removed", { title: entryName(entry) }),
          action: { label: t("common.undo"), onClick: () => settle(writes.restore.mutateAsync({ itemId: entry.item.id, before }), () => {}, failed) },
        }),
      failed,
    );
  };

  const first = entries[0];
  return (
    <Page
      title={playlist.name}
      crumbs={[{ to: "/playlists", label: t("playlists.title") }]}
      actions={
        <>
          {first && (
            <Button asChild variant="primary">
              <PlayLink to={queueUrl(first, playlist.id)} data-nav-entry="">
                <Icon icon={Play} size="md" />
                {t("playlists.play")}
              </PlayLink>
            </Button>
          )}
          <Menu label={t("playlists.actions", { name: playlist.name })} trigger={<IconButton icon={Ellipsis} label={t("playlists.actions", { name: playlist.name })} variant="secondary" />}>
            <MenuItem onSelect={() => setRenaming(true)}>{t("playlists.rename")}</MenuItem>
            <MenuSeparator />
            <MenuItem danger onSelect={() => setDeleting(true)}>
              {t("playlists.delete")}
            </MenuItem>
          </Menu>
        </>
      }
    >
      <p className={shared.muted}>{joinMeta([t("playlists.titles", { count: playlist.itemCount }), playlist.runtimeMs > 0 && formatRuntime(playlist.runtimeMs)])}</p>
      <p className="visually-hidden" aria-live="polite">
        {announced}
      </p>
      {entries.length === 0 ? (
        <EmptyState title={t("playlists.emptyTitle")}>{t("playlists.emptyBody")}</EmptyState>
      ) : (
        <VirtualList
          items={entries}
          keyOf={(e) => e.item.id}
          estimateSize={112}
          label={playlist.name}
          onMove={move}
          handleLabel={(e) => t("playlists.drag", { title: entryName(e) })}
          renderRow={(entry, index, drag) => (
            <EntryRow
              entry={entry}
              playlistId={playlist.id}
              drag={drag}
              first={index === 0}
              last={index === entries.length - 1}
              onMove={(by) => move(index, index + by)}
              onRemove={() => removeAt(index)}
            />
          )}
        />
      )}
      {renaming && (
        <NameDialog
          title={t("playlists.renameTitle")}
          label={t("playlists.name")}
          confirmLabel={t("playlists.renameConfirm")}
          requiredText={t("playlists.nameRequired")}
          maxLength={MAX_PLAYLIST_NAME}
          initialName={playlist.name}
          onSubmit={(name) => rename.mutateAsync({ id: playlist.id, name }).then(() => setRenaming(false))}
          onClose={() => setRenaming(false)}
        />
      )}
      <ConfirmDialog
        open={deleting}
        onOpenChange={(open) => {
          setDeleting(open);
          if (!open) remove.reset();
        }}
        title={t("playlists.deleteTitle", { name: playlist.name })}
        consequence={t("playlists.deleteConsequence")}
        confirmLabel={t("playlists.delete")}
        busy={remove.isPending}
        error={remove.error ? <FormError>{errorText(remove.error)}</FormError> : null}
        onConfirm={() =>
          settle(
            remove.mutateAsync(playlist.id),
            () => {
              toast({ title: t("playlists.deleted", { name: playlist.name }) });
              void navigate("/playlists", { replace: true });
            },
            () => {},
          )
        }
      />
    </Page>
  );
}

function EntryRow({
  entry,
  playlistId,
  drag,
  first,
  last,
  onMove,
  onRemove,
}: {
  entry: PlaylistEntry;
  playlistId: number;
  drag: RowDrag | null;
  first: boolean;
  last: boolean;
  onMove: (by: -1 | 1) => void;
  onRemove: () => void;
}) {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const playOff = usePlayOff();
  const { item } = entry;
  const name = entryName(entry);
  const meta =
    item.kind === "episode"
      ? joinMeta([entry.seriesTitle, episodeLabel(entry.seasonNumber, item.indexNumber, item.indexNumberEnd), formatRuntime(item.runtimeMs), isWatched(item) && t("media.watched")])
      : joinMeta([item.year, formatRuntime(item.runtimeMs), isWatched(item) && t("media.watched")]);
  // Alt+↑/↓ on any of the row's controls move the entry (DESIGN.md §6.4); focus stays where it
  // was once the list redraws.
  const onKeyDown = (e: KeyboardEvent<HTMLElement>) => {
    if (!e.altKey || e.ctrlKey || e.metaKey || e.shiftKey || (e.key !== "ArrowUp" && e.key !== "ArrowDown")) return;
    const by = e.key === "ArrowUp" ? -1 : 1;
    if ((by === -1 && first) || (by === 1 && last)) return;
    e.preventDefault();
    const focused = document.activeElement as HTMLElement | null;
    onMove(by);
    requestAnimationFrame(() => {
      if (focused?.isConnected && document.activeElement !== focused) focused.focus({ preventScroll: true });
      focused?.scrollIntoView({ block: "nearest" });
    });
  };
  return (
    <div className={s.entry}>
      {drag?.handle}
      <PlayLink to={queueUrl(entry, playlistId)} className={s.thumb} aria-label={t("playlists.playFromTitle", { title: name })} onKeyDown={onKeyDown}>
        <Artwork item={item} kind={item.kind === "episode" ? "thumb" : "backdrop"} shape="landscape" width={200} />
        <span className={s.thumbProgress}>
          <ProgressBar value={progressOf(item)} />
        </span>
      </PlayLink>
      <div className={s.info}>
        <Link to={`/item/${item.id}`} className={s.title} title={item.title} onKeyDown={onKeyDown}>
          {item.title}
        </Link>
        {meta && <p className={s.meta}>{meta}</p>}
      </div>
      <Menu
        label={t("playlists.entryActions", { title: name })}
        trigger={<IconButton icon={Ellipsis} label={t("playlists.entryActions", { title: name })} variant="ghost" onKeyDown={onKeyDown} />}
      >
        {playOff && <MenuNote>{playOff}</MenuNote>}
        <MenuItem disabled={Boolean(playOff)} onSelect={() => void navigate(queueUrl(entry, playlistId))}>{t("playlists.playFrom")}</MenuItem>
        <MenuItem disabled={first} onSelect={() => onMove(-1)} shortcut="Alt+↑">
          {t("playlists.moveUp")}
        </MenuItem>
        <MenuItem disabled={last} onSelect={() => onMove(1)} shortcut="Alt+↓">
          {t("playlists.moveDown")}
        </MenuItem>
        <MenuSeparator />
        <MenuItem danger onSelect={onRemove}>
          {t("playlists.remove")}
        </MenuItem>
      </Menu>
    </div>
  );
}
