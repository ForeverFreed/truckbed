import { lazy, Suspense, type ReactElement, type ReactNode } from "react";

// Radix Tooltip and floating-ui load after first paint. Until then children render normally:
// every tooltip is supplementary to an accessible label, never the only way to use a control.
const TooltipImpl = lazy(() => import("./TooltipImpl").then((m) => ({ default: m.TooltipImpl })));

/**
 * Plain-text tooltip (DESIGN.md §6.6): after 500 ms of hover, immediately on keyboard focus.
 * Never interactive. Each tooltip carries its own Radix provider (`TooltipImpl`).
 */
export function Tooltip({ content, children, side = "top" }: { content: ReactNode; children: ReactElement; side?: "top" | "bottom" | "left" | "right" }) {
  return (
    <Suspense fallback={children}>
      <TooltipImpl content={content} side={side}>
        {children}
      </TooltipImpl>
    </Suspense>
  );
}
