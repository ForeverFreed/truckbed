import { Tooltip as T } from "radix-ui";
import type { ReactElement, ReactNode } from "react";
import { usePortalContainer } from "./portal";
import s from "./Tooltip.module.css";

/**
 * Loaded after first paint by Tooltip.tsx (the JS budget). Each tooltip carries its own
 * provider: an app-wide one would have to wrap the whole app in a lazy boundary, which
 * remounts everything (focus, scroll, form input) the moment this chunk arrives. So there is no
 * skip delay between tooltips: moving to the next one waits the full delay again.
 */
export function TooltipImpl({ content, children, side = "top" }: { content: ReactNode; children: ReactElement; side?: "top" | "bottom" | "left" | "right" }) {
  const container = usePortalContainer();
  return (
    <T.Provider delayDuration={500} skipDelayDuration={0}>
      <T.Root>
        <T.Trigger asChild>{children}</T.Trigger>
        <T.Portal container={container}>
          <T.Content className={s.tooltip} side={side} sideOffset={6} collisionPadding={8}>
            {content}
          </T.Content>
        </T.Portal>
      </T.Root>
    </T.Provider>
  );
}
