import type { ReactNode } from "react";

export function Spinner({ small }: { small?: boolean }) {
  return <span className={small ? "spinner spinner-sm" : "spinner"} aria-hidden="true" />;
}

export function Loading({ label = "Loading…", fullscreen }: { label?: string; fullscreen?: boolean }) {
  return (
    <div className={fullscreen ? "center-screen" : "state"} role="status" aria-live="polite">
      <Spinner />
      <p className="muted">{label}</p>
    </div>
  );
}

export function ErrorState({
  title = "Something went wrong",
  message,
  onRetry,
}: {
  title?: string;
  message: string;
  onRetry?: () => void;
}) {
  return (
    <div className="state" role="alert">
      <h2>{title}</h2>
      <p className="muted">{message}</p>
      {onRetry && (
        <button type="button" className="btn" onClick={onRetry}>
          Try again
        </button>
      )}
    </div>
  );
}

export function EmptyState({ title, children }: { title: string; children?: ReactNode }) {
  return (
    <div className="state">
      <h2>{title}</h2>
      {children}
    </div>
  );
}

export function InlineError({ message }: { message: string | null }) {
  if (!message) return null;
  return (
    <p className="form-error" role="alert">
      {message}
    </p>
  );
}
