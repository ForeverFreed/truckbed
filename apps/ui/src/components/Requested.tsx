import { Suspense, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Optional } from "./Boundary";
import { toast } from "./Toast";

/**
 * Around a deferred piece of a page that the viewer asked for, such as a dialog from a menu
 * (DESIGN.md §9, part of the shell missing). Where its code can't be loaded any more, a toast says
 * so and offers Reload, `onGone` takes the piece away again, and the page stays as it is.
 */
export function Requested({ onGone, children }: { onGone: () => void; children: ReactNode }) {
  const { t } = useTranslation();
  const gone = () => {
    onGone();
    toast({
      title: t("states.outdatedTitle"),
      description: t("states.outdatedBody"),
      tone: "error",
      action: { label: t("common.reload"), onClick: () => window.location.reload() },
    });
  };
  return (
    <Optional onFailed={gone}>
      <Suspense fallback={null}>{children}</Suspense>
    </Optional>
  );
}
