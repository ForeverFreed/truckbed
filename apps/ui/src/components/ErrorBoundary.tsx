import { Component, useEffect, useRef, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { useLocation } from "react-router";
import { isChunkError } from "@/lib/chunkErrors";
import { Button } from "./Button";
import { ErrorState } from "./States";

type BoundaryProps = {
  /** A new value tries the children again. */
  resetKey: string;
  /** Around the message, where there is no page to hold it. */
  frame?: (message: ReactNode) => ReactNode;
  children: ReactNode;
};

/** The app's one class component: React catches what a render throws only in one (DESIGN.md §18). */
class Boundary extends Component<BoundaryProps, { failed: { error: unknown } | null }> {
  override state: { failed: { error: unknown } | null } = { failed: null };

  static getDerivedStateFromError(error: unknown) {
    return { failed: { error } };
  }

  override componentDidUpdate(before: BoundaryProps) {
    if (this.state.failed && before.resetKey !== this.props.resetKey) this.setState({ failed: null });
  }

  override render() {
    const { failed } = this.state;
    if (!failed) return this.props.children;
    const message = <ReloadState error={failed.error} />;
    return this.props.frame ? this.props.frame(message) : message;
  }
}

/**
 * Shows a page-level error with Reload (DESIGN.md §9) where its children stopped with an error or
 * couldn't be loaded, instead of React taking the whole app off the screen. Going to another page
 * tries again. Its code and strings are in the initial bundle: nothing here may be lazy.
 */
export function ErrorBoundary(props: Omit<BoundaryProps, "resetKey">) {
  return <Boundary {...props} resetKey={useLocation().key} />;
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
