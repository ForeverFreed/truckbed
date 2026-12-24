import type { AddToPlaylistResult } from "@truckbed/api-client";
import type { TFunction } from "i18next";
import { useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { hasCode } from "@/api/client";
import { MAX_PLAYLIST_NAME, useAddToPlaylist, useCreatePlaylist, usePlaylists } from "@/api/playlists";
import { errorText } from "@/lib/errors";
import { formatNumber, formatRuntime, joinMeta } from "@/lib/format";
import { AddToDialog, type AddTarget } from "./AddToDialog";
import { toast } from "./Toast";

/** What adding to `name` did, as a toast's title. */
function resultText(t: TFunction, result: AddToPlaylistResult, name: string): string {
  const total = result.added + result.alreadyThere;
  if (result.added === 0) return t("playlists.alreadyIn", { count: total, name });
  if (result.alreadyThere === 0) return t("playlists.added", { count: result.added, name });
  return t("playlists.addedSome", { added: formatNumber(result.added), total: formatNumber(total), name });
}

/**
 * Add titles to a playlist (docs/decisions.md#playlists): the add-to picker with the viewer's
 * playlists, or a new one. A series or season goes in as its episodes. A lazy chunk: the card,
 * details and bulk menus load it when it opens. `title` names a single title; without it the
 * dialog counts `itemIds`.
 */
export default function AddToPlaylist({ itemIds, title, onAdded, onClose }: { itemIds: number[]; title?: string; onAdded?: () => void; onClose: () => void }) {
  const { t } = useTranslation();
  const playlists = usePlaylists();
  const add = useAddToPlaylist();
  const create = useCreatePlaylist();
  const [failure, setFailure] = useState<string | null>(null);
  /** The playlist "Create and add" made while the adding failed: the same name tried again fills it. */
  const made = useRef<{ typed: string; id: number; name: string } | null>(null);
  const busy = add.isPending || create.isPending;

  const failed = (name: string) => (e: unknown) =>
    setFailure(hasCode(e, "playlist_full") ? t("playlists.full", { name }) : hasCode(e, "playlist_limit") ? t("playlists.tooMany") : errorText(e));
  const addTo = (id: number, name: string) =>
    add.mutateAsync({ id, itemIds }).then((result) => {
      toast({ title: resultText(t, result, name) });
      onAdded?.();
      onClose();
    });

  const targets: AddTarget[] | undefined = playlists.data?.map((p) => ({
    id: p.id,
    name: p.name,
    detail: joinMeta([t("playlists.titles", { count: p.itemCount }), p.runtimeMs > 0 && formatRuntime(p.runtimeMs)]),
  }));

  return (
    <AddToDialog
      title={t("playlists.addTitle")}
      description={title ? t("playlists.addOne", { title }) : t("playlists.addMany", { count: itemIds.length, formatted: formatNumber(itemIds.length) })}
      targets={targets}
      loadError={playlists.error}
      onRetry={() => void playlists.refetch()}
      emptyText={t("playlists.none")}
      newLabel={t("playlists.newName")}
      createLabel={t("playlists.createAndAdd")}
      nameRequired={t("playlists.nameRequired")}
      maxName={MAX_PLAYLIST_NAME}
      busy={busy}
      failure={failure}
      onPick={(target) => {
        setFailure(null);
        addTo(target.id, target.name).catch(failed(target.name));
      }}
      onCreate={(name) => {
        setFailure(null);
        const again = made.current?.typed === name ? made.current : null;
        (again
          ? addTo(again.id, again.name)
          : create.mutateAsync(name).then((playlist) => {
              made.current = { typed: name, id: playlist.id, name: playlist.name };
              return addTo(playlist.id, playlist.name);
            })
        ).catch(failed(name));
      }}
      onClose={onClose}
    />
  );
}
