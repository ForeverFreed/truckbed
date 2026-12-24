import { Info, RefreshCw, RotateCw, TriangleAlert } from "lucide-react";
import { useState } from "react";
import { useTranslation } from "react-i18next";
import { useLibraryMutations, useRestartServer, useSettings } from "@/api/queries";
import { Button } from "@/components/Button";
import { ConfirmDialog } from "@/components/Dialog";
import { FormError } from "@/components/Field";
import { Notice } from "@/components/Notice";
import { toast } from "@/components/Toast";
import { errorText } from "@/lib/errors";
import { useAccess } from "@/lib/session";
import { canRestart } from "@/lib/settingsEntries";
import { managedFields } from "@/lib/settingsSchema";
import { settle } from "@/lib/settle";
import s from "./Settings.module.css";
import "@/i18n/admin";

/**
 * Restarting the server (DESIGN.md §11: changes that need a restart say so and offer it).
 * The confirmation names the consequence; while the server is away the button says so, and
 * once `/health` answers again everything is refetched.
 */
export function RestartButton({ variant = "secondary" }: { variant?: "primary" | "secondary" }) {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  const restart = useRestartServer();
  return (
    <>
      <Button variant={variant} icon={RotateCw} onClick={() => setOpen(true)} loading={restart.isPending}>
        {restart.isPending ? t("restart.restarting") : t("restart.now")}
      </Button>
      <ConfirmDialog
        open={open}
        onOpenChange={(o) => {
          if (restart.isPending) return;
          setOpen(o);
          if (!o) restart.reset();
        }}
        title={t("restart.title")}
        consequence={restart.isPending ? t("restart.waiting") : t("restart.consequence")}
        confirmLabel={restart.isPending ? t("restart.restarting") : t("restart.now")}
        confirmVariant="primary"
        busy={restart.isPending}
        error={restart.error ? <FormError>{errorText(restart.error)}</FormError> : null}
        onConfirm={() =>
          // A promise, not mutate callbacks: the notice holding this button goes away once the
          // refetch shows no restart pending, and the confirmation toast must still show.
          void restart
            .mutateAsync()
            .then(() => {
              setOpen(false);
              toast({ title: t("restart.done") });
            })
            .catch(() => {})
        }
      />
    </>
  );
}

/**
 * Above every Server page while saved changes wait for a restart, for whoever can restart the
 * server or manages a setting that needs one.
 */
export function RestartNotice() {
  const { t } = useTranslation();
  const can = useAccess();
  const view = useSettings().data;
  if (!view?.restartRequired || !(can("server") || managedFields(view, can).some((f) => f.restart))) return null;
  return (
    <Notice role="status" icon={TriangleAlert} className={s.areaNotice} action={canRestart(view, can) && <RestartButton />}>
      {!can("server") ? t("admin.restart.pendingAsk") : view.canRestart ? t("restart.pending") : t("restart.pendingManual")}
    </Notice>
  );
}

/**
 * Above every Server page after a setting marked `x-rescan` changed (metadata language,
 * TMDB, artwork), for whoever manages the libraries or such a setting: titles already in the
 * libraries keep their old details until their metadata is refreshed. While a restart is
 * pending the refresh would still use the old settings, so the notice only says what to do
 * afterwards.
 */
export function RefreshMetadataNotice() {
  const { t } = useTranslation();
  const can = useAccess();
  const view = useSettings().data;
  const { refreshAll } = useLibraryMutations();
  // The refresh is library work: without that permission the notice only says what's needed.
  const refreshes = can("manage_libraries");
  if (!view?.metadataRefreshSuggested || !(refreshes || managedFields(view, can).some((f) => f.rescan))) return null;
  const waiting = view.restartRequired;
  return (
    <Notice
      role="status"
      icon={Info}
      tone="info"
      className={s.areaNotice}
      action={
        !waiting &&
        refreshes && (
          <Button
            icon={RefreshCw}
            loading={refreshAll.isPending}
            onClick={() =>
              settle(
                refreshAll.mutateAsync(),
                () => toast({ title: t("refresh.started") }),
                (e) => toast({ title: errorText(e), tone: "error" }),
              )
            }
          >
            {t("admin.libraries.refreshMetadata")}
          </Button>
        )
      }
    >
      {waiting ? t("refresh.afterRestart") : t("refresh.suggested")}
    </Notice>
  );
}
