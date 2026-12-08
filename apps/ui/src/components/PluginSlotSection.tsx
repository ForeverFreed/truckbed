import type { UseQueryResult } from "@tanstack/react-query";
import { useId, useLayoutEffect, useRef } from "react";
import { useTranslation } from "react-i18next";
import { SlotError, slotLoading, useSlotAction, type SlotSource } from "@/api/pluginSlots";
import { cx } from "@/lib/cx";
import { slotImageSrc, type SlotItem } from "@/lib/pluginSlot";
import { UrlArtwork } from "./Artwork";
import { Badge } from "./Badge";
import { Button } from "./Button";
import { Delayed, Skeleton, SkeletonText } from "./Skeleton";
import { SpokenLabel } from "./SpokenLabel";
import s from "./PluginSlotSection.module.css";

/**
 * A plugin's section of results in search (DESIGN.md §6.11): a heading (the slot's title),
 * then a row per result with a small picture, its title, subtitle and status, and its actions
 * as buttons. Results aren't library titles: no link, no card menu, no watched state. Every
 * text is the plugin's, shown as text. Loads and fails on its own; with no results it isn't
 * shown at all.
 */
export function PluginSlotSection({ source, q, result }: { source: SlotSource; q: string; result: UseQueryResult<SlotItem[]> }) {
  const { t } = useTranslation();
  const headingId = useId();
  const items = result.data ?? [];
  const failed = result.isError;
  if (!failed && items.length === 0 && !slotLoading(result)) return null;
  const message = result.error instanceof SlotError ? result.error.pluginMessage : null;
  return (
    <section className={s.section} aria-labelledby={headingId}>
      <h2 id={headingId} className={s.heading}>
        {source.slot.title}
      </h2>
      {failed && (
        <div className={s.error}>
          <p className={s.errorText}>{message ?? t("pluginSlots.failed")}</p>
          <Button variant="secondary" size="sm" loading={result.isFetching} onClick={() => void result.refetch()}>
            {t("common.retry")}
          </Button>
        </div>
      )}
      {items.length > 0 ? (
        <ul className={s.list} data-nav-group="grid">
          {items.map((item) => (
            <SlotRow key={item.id} source={source} item={item} q={q} stale={result.isPlaceholderData} />
          ))}
        </ul>
      ) : (
        !failed && (
          <Delayed>
            <ul className={s.list} aria-hidden="true">
              {Array.from({ length: 3 }, (_, i) => (
                <li key={i} className={s.item}>
                  <Skeleton className={s.skeletonArt} />
                  <span className={cx(s.info, s.skeletonInfo)}>
                    <SkeletonText lines={2} />
                  </span>
                </li>
              ))}
            </ul>
          </Delayed>
        )
      )}
    </section>
  );
}

const FOCUSABLE = "button:not(:disabled)";

/** `stale`: the last query's results, shown while this one's load; their actions wait for these. */
function SlotRow({ source, item, q, stale }: { source: SlotSource; item: SlotItem; q: string; stale: boolean }) {
  const { t } = useTranslation();
  const act = useSlotAction(source);
  const row = useRef<HTMLLIElement>(null);
  // An action was pressed here: once it's done, focus stays in the section even if its button went.
  const keepFocus = useRef(false);
  const pending = act.isPending ? act.variables.action : null;
  const src = slotImageSrc(source.plugin.id, item.image, source.plugin.imageHosts);

  useLayoutEffect(() => {
    if (!keepFocus.current || act.isPending) return;
    keepFocus.current = false;
    const el = row.current;
    const active = document.activeElement;
    if (!el || (active && active !== document.body && active.isConnected)) return;
    // The pressed button is gone: this item's first action, else the nearest one after it in
    // the section, else before it, else the item itself.
    const section = el.closest("section");
    const all = section ? Array.from(section.querySelectorAll<HTMLElement>(FOCUSABLE)) : [];
    const after = all.find((b) => (el.compareDocumentPosition(b) & Node.DOCUMENT_POSITION_FOLLOWING) !== 0);
    const target = el.querySelector<HTMLElement>(FOCUSABLE) ?? after ?? all[all.length - 1];
    if (target) target.focus();
    else {
      // Not a tab stop otherwise: a click on the row mustn't take focus.
      el.tabIndex = -1;
      el.focus();
    }
  }, [item, act.isPending]);

  return (
    <li ref={row} className={s.item}>
      <UrlArtwork src={src} shape="poster" className={s.art} />
      <div className={s.info}>
        <p className={s.title} title={item.title}>
          {item.title}
        </p>
        {item.subtitle && <p className={s.subtitle}>{item.subtitle}</p>}
        {item.status && <Badge className={s.status}>{item.status}</Badge>}
        {item.actions.length > 0 && (
          <div className={s.actions}>
            {item.actions.map((a) => (
              <Button
                key={a.id}
                size="sm"
                variant="secondary"
                className={s.action}
                loading={pending === a.id}
                disabled={stale || (pending !== null && pending !== a.id)}
                onClick={() => {
                  keepFocus.current = true;
                  act.mutate({ item: item.id, action: a.id, q });
                }}
              >
                <SpokenLabel spoken={t("pluginSlots.actionFor", { action: a.label, title: item.title })}>{a.label}</SpokenLabel>
              </Button>
            ))}
          </div>
        )}
      </div>
    </li>
  );
}
