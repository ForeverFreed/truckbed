import { Component, type ReactNode } from "react";
import { isChunkError } from "@/lib/chunkErrors";

type BoundaryProps = {
  /** A new value tries the children again. */
  resetKey?: string;
  /** What shows in the children's place. An error it throws goes on to the next boundary up. */
  fallback: (error: unknown) => ReactNode;
  /** Once `fallback` shows. */
  onFailed?: () => void;
  children: ReactNode;
};

/** The app's one class component: React catches what a render throws only in one (DESIGN.md §18). */
export class Boundary extends Component<BoundaryProps, { failed: { error: unknown } | null }> {
  override state: { failed: { error: unknown } | null } = { failed: null };

  static getDerivedStateFromError(error: unknown) {
    return { failed: { error } };
  }

  override componentDidCatch() {
    this.props.onFailed?.();
  }

  override componentDidUpdate(before: BoundaryProps) {
    if (this.state.failed && before.resetKey !== this.props.resetKey) this.setState({ failed: null });
  }

  override render() {
    const { failed } = this.state;
    return failed ? this.props.fallback(failed.error) : this.props.children;
  }
}

/**
 * Around a deferred piece the page works without (DESIGN.md §9): where its code couldn't be
 * loaded, `fallback` shows in its place. Any other error is a page's or the app's to show.
 */
export function Optional({ fallback = null, onFailed, children }: { fallback?: ReactNode; onFailed?: () => void; children: ReactNode }) {
  const missing = (error: unknown) => {
    if (!isChunkError(error)) throw error;
    return fallback;
  };
  return (
    <Boundary fallback={missing} onFailed={onFailed}>
      {children}
    </Boundary>
  );
}
