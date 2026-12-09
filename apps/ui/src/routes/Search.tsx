import { Search as SearchIcon, X } from "lucide-react";
import { useRef } from "react";
import { useTranslation } from "react-i18next";
import { useSearchParams } from "react-router";
import { useUiExtensions } from "@/api/extensions";
import { asksPlugins, slotLoading, useSlotResults, type SlotSource } from "@/api/pluginSlots";
import { useSearch } from "@/api/queries";
import { IconButton } from "@/components/Button";
import { TextInput } from "@/components/Field";
import { Icon } from "@/components/Icon";
import { MediaCard } from "@/components/MediaCard";
import { Page } from "@/components/Page";
import { PluginSlotSection } from "@/components/PluginSlotSection";
import { PullToRefresh } from "@/components/PullToRefresh";
import { rowWidth } from "@/components/Row";
import { Delayed, Skeleton } from "@/components/Skeleton";
import { EmptyState, ErrorState } from "@/components/States";
import { cx } from "@/lib/cx";
import { useDraft } from "@/lib/useDraft";
import shared from "@/styles/shared.module.css";
import grid from "./Grid.module.css";
import s from "./Search.module.css";

/**
 * Search across every library the user can see, then a section per plugin that adds results
 * to search (§6.11), each loading on its own. The query lives in the URL (§5.2).
 */
export default function Search() {
  const { t } = useTranslation();
  const [params, setParams] = useSearchParams();
  const q = params.get("q") ?? "";
  // Typing reaches the URL once it pauses; replace, so Back leaves search instead of replaying keystrokes.
  const [input, setInput] = useDraft(q, (next) => setParams(next ? { q: next } : {}, { replace: true }), { delay: 250, trim: true });
  const inputRef = useRef<HTMLInputElement>(null);
  const results = useSearch(q);
  const extensions = useUiExtensions(true);
  const sources: SlotSource[] = (extensions.data?.plugins ?? []).flatMap((plugin) =>
    plugin.slots.filter((slot) => slot.slot === "search_results").map((slot) => ({ plugin, slot })),
  );
  const slots = useSlotResults(sources, q);
  const asking = asksPlugins(q);
  // A plugin may still add results: the page's empty state waits for every section.
  const pluginResults =
    asking && ((extensions.isPending && extensions.isFetching) || slots.some((r) => slotLoading(r) || (r.data?.length ?? 0) > 0));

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
      <p className={cx(s.count, shared.live)} aria-live="polite">
        {!q || !results.data
          ? ""
          : results.data.length > 0
            ? t("search.count", { count: results.data.length })
            : pluginResults
              ? t("search.noLibraryResults", { query: q })
              : ""}
      </p>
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
        !pluginResults && <EmptyState title={t("search.noResults", { query: q })} />
      ) : (
        <>
          <ul className={grid.posters} data-nav-group="grid">
            {results.data.map((item) => (
              <li key={item.id}>
                <MediaCard item={item} width={rowWidth("poster")} shape="poster" />
              </li>
            ))}
          </ul>
        </>
      )}
      {asking &&
        sources.map((source, i) => {
          const result = slots[i];
          return result && <PluginSlotSection key={`${source.plugin.id}:${source.slot.route}`} source={source} q={q} result={result} />;
        })}
    </Page>
  );
}
