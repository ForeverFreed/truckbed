import { useEffect, useRef, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { useLocation } from "react-router";
import { isChunkError } from "@/lib/chunkErrors";
import { Boundary } from "./Boundary";
import { Button } from "./Button";
import { ErrorState } from "./States";

/**
 * Shows a page-level error with Reload (DESIGN.md §9) where its children stopped with an error or
 * couldn't be loaded, instead of React taking the whole app off the screen. Going to another page
 * tries again. Its code and strings are in the initial bundle: nothing here may be lazy.
 * `frame` goes around the message, where there is no page to hold it.
 */
export function ErrorBoundary({ frame = (message) => message, children }: { frame?: (message: ReactNode) => ReactNode; children: ReactNode }) {
  return (
    <Boundary resetKey={useLocation().key} fallback={(error) => frame(<ReloadState error={error} />)}>
      {children}
    </Boundary>
  );
}

function ReloadState({ error }: { error: unknown }) {
  const { t } = useTranslation();
  const reload = useRef<HTMLButtonElement>(null);
  // Focused so a remote's OK works at once. A frame later, because the shell moves focus to the
  // page area as a new page opens, after this appears.
  useEffect(() => {
    const frame = requestAnimationFrame(() => reload.current?.focus());
    return () => cancelAnimationFrame(frame);
  }, []);
  const outdated = isChunkError(error);
  return (
    <ErrorState
      error={error}
      title={outdated ? t("states.outdatedTitle") : t("states.stoppedTitle")}
      body={outdated ? t("states.outdatedBody") : t("states.stoppedBody")}
      action={
        <Button ref={reload} onClick={() => window.location.reload()}>
          {t("common.reload")}
        </Button>
      }
      page
    />
  );
}
