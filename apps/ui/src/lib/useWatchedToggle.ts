import { useTranslation } from "react-i18next";
import { useSetPlayed } from "@/api/queries";
import { toast } from "@/components/Toast";
import { errorText } from "./errors";
import { settle } from "./settle";

type Watchable = {
  id: number;
  title: string;
  kind: string;
  userData: { played: boolean };
  childCount?: number;
  unplayedCount?: number;
};

/** Whether an item counts as watched (a series/season: every episode watched). */
export function isWatched(item: Watchable): boolean {
  if (item.kind === "series" || item.kind === "season") return (item.childCount ?? 0) > 0 && (item.unplayedCount ?? 1) === 0;
  return item.userData.played;
}

/** Mark watched/unwatched: optimistic, with Undo in the toast (DESIGN.md §6.7, §7.3). */
export function useWatchedToggle(item: Watchable) {
  const { t } = useTranslation();
  const setPlayed = useSetPlayed();
  const failed = (e: unknown) => toast({ title: errorText(e), tone: "error" });
  return () => {
    const played = !isWatched(item);
    settle(
      setPlayed.mutateAsync({ id: item.id, played }),
      () =>
        toast({
          title: played ? t("item.markedWatched", { title: item.title }) : t("item.markedUnwatched", { title: item.title }),
          action: { label: t("common.undo"), onClick: () => settle(setPlayed.mutateAsync({ id: item.id, played: !played }), () => {}, failed) },
        }),
      failed,
    );
  };
}
