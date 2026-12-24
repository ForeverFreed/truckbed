import { useIsFetching, useIsMutating } from "@tanstack/react-query";
import { CloudOff, Lock, SearchX } from "lucide-react";
import { useContext, useEffect, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import { useServerReachable } from "@/api/connection";
import { errorDetail, errorText } from "@/lib/errors";
import { cx } from "@/lib/cx";
import { InPage, usePageTitle } from "@/lib/pageTitle";
import shared from "@/styles/shared.module.css";
import { Button } from "./Button";
import { Disclosure } from "./Disclosure";
import { Icon } from "./Icon";
import s from "./States.module.css";

// The states every view handles (DESIGN.md §9). Loading is a layout-shaped skeleton
// (`Skeleton`, `Delayed`); these cover empty, error, not found, no access and offline.

export function EmptyState({ title, children, action }: { title: string; children?: ReactNode; action?: ReactNode }) {
  return (
    <div className={s.state}>
      <h2 className={s.title}>{title}</h2>
      {children && <div className={s.body}>{children}</div>}
      {action && <div className={s.actions}>{action}</div>}
    </div>
  );
}

/**
 * Names the page (browser tab, top bar) for a state shown instead of one, so the last page's
 * title doesn't stay. Inside a `Page`, the page's own title stands.
 */
function PageTitle({ title }: { title: string }) {
  return useContext(InPage) ? null : <SetTitle title={title} />;
}

function SetTitle({ title }: { title: string }) {
  usePageTitle(title);
  return null;
}

/**
 * A recoverable error where the content would be: plain words, Retry (or another `action`), and
 * the technical reason behind "Details" (§9). `page` fills the content area and names the page;
 * the shell stays usable. Under a `title`, `body` replaces the words for the error itself.
 */
export function ErrorState({
  error,
  title,
  body,
  onRetry,
  action,
  page,
  children,
}: {
  error: unknown;
  title?: string;
  body?: string;
  onRetry?: () => void;
  action?: ReactNode;
  page?: boolean;
  children?: ReactNode;
}) {
  const { t } = useTranslation();
  const detail = errorDetail(error);
  return (
    <div className={cx(s.state, page && s.page)} role="alert">
      {page && <PageTitle title={title ?? t("states.errorTitle")} />}
      <h2 className={s.title}>{title ?? errorText(error)}</h2>
      {title && <p className={s.body}>{body ?? errorText(error)}</p>}
      {children}
      <div className={s.actions}>
        {onRetry && (
          <Button variant="secondary" onClick={onRetry}>
            {t("common.retry")}
          </Button>
        )}
        {action}
      </div>
      {detail && (
        <Disclosure summary={t("common.details")} size="sm">
          <p className={s.detail}>{detail}</p>
        </Disclosure>
      )}
    </div>
  );
}

/** "This item no longer exists" (§9), with a way home. */
export function NotFound({ title, body }: { title?: string; body?: string }) {
  const { t } = useTranslation();
  const heading = title ?? t("states.notFoundTitle");
  return (
    <div className={cx(s.state, s.page)}>
      <PageTitle title={heading} />
      <Icon icon={SearchX} size="lg" className={s.icon} />
      <h2 className={s.title}>{heading}</h2>
      <p className={s.body}>{body ?? t("states.notFoundBody")}</p>
      <div className={s.actions}>
        <Button asChild variant="secondary">
          <Link to="/">{t("states.goHome")}</Link>
        </Button>
      </div>
    </div>
  );
}

/** "You don't have access to this." (§9), never a raw 403. */
export function PermissionDenied() {
  const { t } = useTranslation();
  return (
    <div className={cx(s.state, s.page)}>
      <PageTitle title={t("states.noAccessTitle")} />
      <Icon icon={Lock} size="lg" className={s.icon} />
      <h2 className={s.title}>{t("states.noAccessTitle")}</h2>
      <div className={s.actions}>
        <Button asChild variant="secondary">
          <Link to="/">{t("states.goHome")}</Link>
        </Button>
      </div>
    </div>
  );
}

/**
 * Persistent slim banner while the server can't be reached; recovers silently (§9). It sticks
 * right under the top bar; `data-offline` on <html> moves whatever else sticks there down by
 * the banner's height (`--banner-h`, tokens.css). The live region is there all the time, empty
 * while the server answers; its explicit `aria-live` keeps it readable behind an open dialog.
 */
export function OfflineBanner() {
  const { t } = useTranslation();
  const reachable = useServerReachable();
  useEffect(() => {
    if (reachable) return;
    document.documentElement.setAttribute("data-offline", "");
    return () => document.documentElement.removeAttribute("data-offline");
  }, [reachable]);
  return (
    <div className={cx(!reachable && s.offline, shared.live)} role="status" aria-live="polite">
      {!reachable && (
        <>
          <Icon icon={CloudOff} size="sm" />
          <span className={s.offlineText}>{t("states.offline")}</span>
        </>
      )}
    </div>
  );
}

/**
 * Thin progress line at the top while anything refetches in the background (§9). `data-busy`
 * is there for as long as anything is being fetched or saved, shown or not.
 */
export function TopProgress() {
  const busy = useIsFetching() + useIsMutating() > 0;
  const [shown, setShown] = useState(false);
  // Shown only after 300 ms of activity, so quick refetches don't flash it.
  useEffect(() => {
    if (!busy) return;
    const t = window.setTimeout(() => setShown(true), 300);
    return () => {
      window.clearTimeout(t);
      setShown(false);
    };
  }, [busy]);
  return <div className={cx(s.progress, busy && shown && s.progressOn)} data-busy={busy || undefined} aria-hidden="true" />;
}