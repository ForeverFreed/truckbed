import type { LibraryActivity } from "@truckbed/api-client";
import { Pause, Play } from "lucide-react";
import { useTranslation } from "react-i18next";
import { useIndexControl } from "@/api/queries";
import { Button } from "@/components/Button";
import { toast } from "@/components/Toast";
import { errorText } from "@/lib/errors";
import { formatNumber } from "@/lib/format";
import shared from "@/styles/shared.module.css";
import s from "./Admin.module.css";
import "@/i18n/admin";

/**
 * The full library index (DESIGN.md §11): how many files the server has read, for their
 * tracks and for fast seeking, and the admin's Pause / Resume. Scans don't wait for it.
 */
export function IndexProgress({ index }: { index: LibraryActivity["index"] }) {
  const { t } = useTranslation();
  const control = useIndexControl((e) => toast({ title: errorText(e), tone: "error" }));
  const paused = index.state === "paused";
  const states = {
    running: t("admin.index.stateRunning"),
    paused: t("admin.index.statePaused"),
    done: t("admin.index.stateDone"),
  };
  // It still counts as running, but reads nothing until the next scan.
  const stops = {
    ffprobeMissing: t("admin.index.stoppedFfprobe"),
    filesUnreadable: t("admin.index.stoppedFiles"),
  } satisfies Record<NonNullable<typeof index.stopped>, string>;
  const state = index.state === "running" && index.stopped ? stops[index.stopped] : states[index.state];
  const rows = [
    { id: "analyzed", label: t("admin.index.analyzed"), done: index.analyzed },
    ...(index.keyframes == null ? [] : [{ id: "keyframes", label: t("admin.index.keyframes"), done: index.keyframes }]),
  ];
  return (
    <div className={s.activity}>
      <div className={s.indexHead}>
        {/* Only the state is announced: the counts change every second while it runs. */}
        <p role="status">{index.files === 0 && !paused ? t("admin.index.empty") : state}</p>
        {/* Always there: an owner may pause before adding a big library. */}
        <Button size="sm" icon={paused ? Play : Pause} onClick={() => control.mutate(!paused)} loading={control.isPending}>
          {paused ? t("admin.index.resume") : t("admin.index.pause")}
        </Button>
      </div>
      {index.files > 0 &&
        rows.map((row) => {
          const pct = Math.min(1, row.done / index.files);
          return (
            <div key={row.id} className={s.indexRow}>
              <p id={`index-${row.id}`}>
                {row.label}
                <span className={shared.mutedSmall}> · {t("admin.libraries.progress", { done: formatNumber(row.done), total: formatNumber(index.files) })}</span>
              </p>
              <span className={s.bar} role="progressbar" aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.floor(pct * 100)} aria-labelledby={`index-${row.id}`}>
                <span className={s.barFill} style={{ transform: `scaleX(${pct})` }} />
              </span>
            </div>
          );
        })}
      <p className={shared.mutedSmall}>{t("admin.index.help")}</p>
    </div>
  );
}
