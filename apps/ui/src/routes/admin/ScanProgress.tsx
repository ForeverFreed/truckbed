import type { LibraryActivity } from "@truckbed/api-client";
import { useTranslation } from "react-i18next";
import { formatNumber } from "@/lib/format";
import s from "./Admin.module.css";
import "@/i18n/admin";

/**
 * What the library worker is doing: the running scan with a determinate bar whenever the
 * total is known (DESIGN.md §6.10), in plain words, and how many are queued.
 */
export function ScanProgress({ activity, nameOf }: { activity: LibraryActivity | undefined; nameOf: (id: number) => string }) {
  const { t } = useTranslation();
  if (!activity || (!activity.running && activity.queued.length === 0)) return null;
  const running = activity.running;
  const phases: Record<string, string> = {
    scanning: t("admin.libraries.phaseScanning"),
    probing: t("admin.libraries.phaseProbing"),
    metadata: t("admin.libraries.phaseMetadata"),
    keyframes: t("admin.libraries.phaseKeyframes"),
  };
  const pct = running && running.total > 0 ? Math.min(1, running.done / running.total) : null;
  return (
    <div className={s.activity} role="status" aria-live="polite">
      <p>
        {running ? (
          <>
            <strong>{nameOf(running.libraryId)}</strong> · {phases[running.phase] ?? running.phase}
            {running.total > 0 && (
              <span className={s.muted}> · {t("admin.libraries.progress", { done: formatNumber(running.done), total: formatNumber(running.total) })}</span>
            )}
          </>
        ) : (
          t("admin.libraries.waiting")
        )}
        {activity.queued.length > 0 && (
          <span className={s.muted}>
            {" "}
            · {t("admin.libraries.queuedNames", { count: activity.queued.length, names: activity.queued.map(nameOf).filter(Boolean).join(", ") })}
          </span>
        )}
      </p>
      {pct !== null && (
        <span
          className={s.bar}
          role="progressbar"
          aria-valuemin={0}
          aria-valuemax={100}
          aria-valuenow={Math.round(pct * 100)}
          aria-label={t("admin.libraries.scanProgress")}
        >
          <span className={s.barFill} style={{ transform: `scaleX(${pct})` }} />
        </span>
      )}
    </div>
  );
}
