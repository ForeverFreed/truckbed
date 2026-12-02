import { Search as SearchIcon, X } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { useSearchParams } from "react-router";
import { useSearch } from "@/api/queries";
import { IconButton } from "@/components/Button";
import { TextInput } from "@/components/Field";
import { Icon } from "@/components/Icon";
import { MediaCard } from "@/components/MediaCard";
import { Page } from "@/components/Page";
import { PullToRefresh } from "@/components/PullToRefresh";
import { Delayed, Skeleton } from "@/components/Skeleton";
import { EmptyState, ErrorState } from "@/components/States";
import grid from "./Grid.module.css";
import s from "./Search.module.css";

/** Search across every library the user can see. The query lives in the URL (§5.2). */
export default function Search() {
  const { t } = useTranslation();
  const [params, setParams] = useSearchParams();
  const q = params.get("q") ?? "";
  const [input, setInput] = useState(q);
  const inputRef = useRef<HTMLInputElement>(null);
  const results = useSearch(q);

  // Debounce typing into the URL; replace, so Back leaves search instead of replaying keystrokes.
  useEffect(() => {
    const next = input.trim();
    if (next === q) return;
    const timer = window.setTimeout(() => setParams(next ? { q: next } : {}, { replace: true }), 250);
    return () => window.clearTimeout(timer);
  }, [input, q, setParams]);

  return (
    <Page
      title={t("nav.search")}
      toolbar={
        <div className={s.box} role="search">
          <Icon icon={SearchIcon} size="md" className={s.icon} />
          <TextInput
            ref={inputRef}
            type="search"
            className={s.input}
            aria-label={t("search.label")}
            placeholder={t("search.placeholder")}
            value={input}
            onChange={(e) => setInput(e.target.value)}
            autoFocus
            maxLength={200}
          />
          {input && (
            <IconButton
              icon={X}
              label={t("search.clear")}
              size="sm"
              className={s.clear}
              onClick={() => {
                setInput("");
                inputRef.current?.focus();
              }}
            />
          )}
        </div>
      }
    >
      {q && <PullToRefresh />}
      {!q ? null : results.error && !results.data ? (
        <ErrorState error={results.error} onRetry={() => void results.refetch()} />
      ) : !results.data ? (
        <Delayed>
          <div className={grid.posters} aria-hidden="true">
            {Array.from({ length: 12 }, (_, i) => (
              <Skeleton key={i} className={grid.skeletonPoster} />
            ))}
          </div>
        </Delayed>
      ) : results.data.length === 0 ? (
        <EmptyState title={t("search.noResults", { query: q })} />
      ) : (
        <>
          <p className={s.count} aria-live="polite">
            {t("search.count", { count: results.data.length })}
          </p>
          <ul className={grid.posters} data-nav-group="grid">
            {results.data.map((item) => (
              <li key={item.id}>
                <MediaCard item={item} width={200} shape="poster" />
              </li>
            ))}
          </ul>
        </>
      )}
    </Page>
  );
}
