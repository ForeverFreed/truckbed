import type { BulkResult } from "@truckbed/api-client";
import { Check, EyeOff, ListPlus, RefreshCw, X } from "lucide-react";
import { lazy, useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { libraryIds, useBulkActions } from "@/api/queries";
import { announce } from "@/lib/announce";
import { cx } from "@/lib/cx";
import { errorText } from "@/lib/errors";
import { formatNumber } from "@/lib/format";
import type { LibraryViewState } from "@/lib/libraryView";
import { useSelectedCount, type Selection } from "@/lib/selection";
import { useCan, usePlaylistsOn } from "@/lib/session";
import { useMediaQuery } from "@/lib/useMediaQuery";
import shared from "@/styles/shared.module.css";
import s from "./BulkBar.module.css";
import { Button, IconButton } from "./Button";
import { Dialog } from "./Dialog";
import { Requested } from "./Requested";
import { toast } from "./Toast";

const AddToPlaylist = lazy(() => import("./AddToPlaylist"));

type Action = "watched" | "unwatched" | "refresh" | "playlist";

/**
 * The bulk action bar (DESIGN.md §10 multi-select): shown while anything is selected, pinned
 * to the bottom of the screen. Count, Select all, then the actions. Large selections go 1000 at
 * a time with progress; items that fail stay selected, with what went wrong behind "View
 * details" (§17: "Done for 497 of 500. 3 failed."). A lazy chunk: only loads once you select.
 */
export default function BulkBar({
  selection,
  libraryId,
  view,
  total,
  titleOf,
}: {
  selection: Selection;
  libraryId: number;
  view: LibraryViewState;
  /** How many items the list has (Select all). */
  total: number;
  /** A selected item's title, when it's loaded (failure details). */
  titleOf: (id: number) => string | undefined;
}) {
  const { t } = useTranslation();
  const count = useSelectedCount(selection);
  const refreshes = useCan("manage_libraries");
  const playlists = usePlaylistsOn();
  const compact = !useMediaQuery("(min-width: 900px)");
  const bulk = useBulkActions();
  const [progress, setProgress] = useState<{ done: number; total: number } | null>(null);
  const [selectingAll, setSelectingAll] = useState(false);
  const [failed, setFailed] = useState<{ result: BulkResult; total: number } | null>(null);
  const [details, setDetails] = useState(false);
  /** The selection being added to a playlist, while the picker is open. */
  const [adding, setAdding] = useState<number[] | null>(null);
  const busy = progress !== null || selectingAll;
  const counted = t("select.count", { count, formatted: formatNumber(count) });
  // The bar arrives with its first count, so the page's announcer says it. While a job runs that
  // it does is enough: its steps can follow each other faster than they could be read.
  const said = progress ? t("common.working") : counted;
  useEffect(() => announce(said), [said]);

  const selectAll = () => {
    setSelectingAll(true);
    libraryIds(libraryId, view)
      .then((ids) => selection.set(ids))
      .catch((e: unknown) => toast({ title: errorText(e), tone: "error" }))
      .finally(() => setSelectingAll(false));
  };

  const run = (action: Action) => {
    const ids = selection.ids();
    if (action === "playlist") {
      setAdding(ids);
      return;
    }
    setFailed(null);
    setProgress({ done: 0, total: ids.length });
    const onProgress = (done: number) => setProgress({ done, total: ids.length });
    const job =
      action === "refresh"
        ? bulk.refresh.mutateAsync({ ids, onProgress })
        : bulk.played.mutateAsync({ ids, played: action === "watched", onProgress });
    job
      .then((result) => {
        if (result.failed.length === 0) {
          const n = result.succeeded.length;
          toast({
            title:
              action === "watched"
                ? t("select.doneWatched", { count: n })
                : action === "unwatched"
                  ? t("select.doneUnwatched", { count: n })
                  : t("select.doneRefresh", { count: n }),
          });
          selection.clear();
        } else {
          // Keep what failed selected, to retry or inspect.
          selection.set(result.failed.map((f) => f.id));
          setFailed({ result, total: ids.length });
        }
      })
      .catch((e: unknown) => toast({ title: errorText(e), tone: "error" }))
      .finally(() => setProgress(null));
  };

  const actions: { id: Action; label: string; icon: typeof Check }[] = [
    { id: "watched", label: t("select.markWatched"), icon: Check },
    { id: "unwatched", label: t("select.markUnwatched"), icon: EyeOff },
    ...(playlists ? [{ id: "playlist" as const, label: t("select.addToPlaylist"), icon: ListPlus }] : []),
    ...(refreshes ? [{ id: "refresh" as const, label: t("select.refresh"), icon: RefreshCw }] : []),
  ];

  return (
    <div className={s.bar} role="region" aria-label={t("select.label")}>
      <IconButton icon={X} label={t("select.exit")} onClick={() => selection.clear()} variant="ghost" size="sm" />
      <p className={s.count}>{progress ? t("select.working", { done: formatNumber(progress.done), total: formatNumber(progress.total) }) : counted}</p>
      <p className={cx(s.failed, shared.live)} role="status">
        {failed && !progress && (
          <>
            {t("select.partial", {
              done: formatNumber(failed.result.succeeded.length),
              total: formatNumber(failed.total),
              failed: formatNumber(failed.result.failed.length),
            })}{" "}
            <button type="button" className={s.link} onClick={() => setDetails(true)}>
              {t("select.details")}
            </button>
          </>
        )}
      </p>
      {count < total && (
        <Button variant="ghost" size="sm" onClick={selectAll} loading={selectingAll} disabled={busy && !selectingAll}>
          {t("select.selectAll", { formatted: formatNumber(total) })}
        </Button>
      )}
      <div className={s.actions}>
        {actions.map((a) =>
          compact ? (
            <IconButton key={a.id} icon={a.icon} label={a.label} onClick={() => run(a.id)} disabled={busy} variant="secondary" size="sm" />
          ) : (
            <Button key={a.id} icon={a.icon} variant="secondary" size="sm" onClick={() => run(a.id)} disabled={busy}>
              {a.label}
            </Button>
          ),
        )}
      </div>
      {adding && (
        <Requested onGone={() => setAdding(null)}>
          <AddToPlaylist itemIds={adding} onAdded={() => selection.clear()} onClose={() => setAdding(null)} />
        </Requested>
      )}
      {failed && (
        <Dialog open={details} onOpenChange={setDetails} title={t("select.failuresTitle")}>
          <ul className={s.failures}>
            {failed.result.failed.map((f) => (
              <li key={f.id}>
                <span className={s.failedTitle}>{titleOf(f.id) ?? t("select.itemId", { id: f.id })}</span>
                <span className={s.failedWhy}>{f.message}</span>
              </li>
            ))}
          </ul>
        </Dialog>
      )}
    </div>
  );
}
