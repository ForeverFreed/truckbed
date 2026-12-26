import { Slot } from "radix-ui";
import { lazy, Suspense, useState, type ComponentProps, type ReactElement, type ReactNode } from "react";
import { Optional } from "./Boundary";

// Radix Tooltip and floating-ui load after first paint. Until then, or without them, children render normally:
// every tooltip is supplementary to an accessible label, never the only way to use a control.
const TooltipImpl = lazy(() => import("./TooltipImpl").then((m) => ({ default: m.TooltipImpl })));

/** What the tooltip gives its control: a ref, handlers and ARIA. */
export type ControlProps = ComponentProps<typeof Slot.Root>;

/**
 * Plain-text tooltip (DESIGN.md §6.6): after 500 ms of hover, immediately on keyboard focus.
 * Never interactive. Each tooltip carries its own Radix provider (`TooltipImpl`).
 *
 * The control (`children`) renders beside the deferred part, not inside it. As the part's fallback
 * first and its child later, it would be a new element once the code arrives, and lose the focus
 * and a press that is under way.
 */
export function Tooltip({ content, children, side = "top" }: { content: ReactNode; children: ReactElement; side?: "top" | "bottom" | "left" | "right" }) {
  const [control, setControl] = useState<ControlProps>({});
  return (
    <>
      <Slot.Root {...control}>{children}</Slot.Root>
      <Optional>
        <Suspense fallback={null}>
          <TooltipImpl content={content} side={side} onControl={setControl} />
        </Suspense>
      </Optional>
    </>
  );
}
