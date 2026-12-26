import { Tooltip as T } from "radix-ui";
import { memo, useCallback, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { usePortalContainer } from "./portal";
import type { ControlProps } from "./Tooltip";
import s from "./Tooltip.module.css";

/** Whether `el` has the focus and shows it, which a click doesn't make it do. Chromium 85 can't tell, and shows every focus. */
const showsFocus = (el: HTMLElement) => el === document.activeElement && (!CSS.supports("selector(:focus-visible)") || el.matches(":focus-visible"));

/** Stands in for the control in Radix's trigger, and hands what Radix gives it to the real one, which `Tooltip` renders. */
function Relay({ onControl, ...props }: ControlProps & { onControl: (props: ControlProps) => void }) {
  useLayoutEffect(() => onControl(props), [onControl, props]);
  return null;
}

/**
 * Loaded after first paint by Tooltip.tsx (the JS budget). Each tooltip carries its own
 * provider: an app-wide one would have to wrap the whole app in a lazy boundary, which
 * remounts everything (focus, scroll, form input) the moment this chunk arrives. So there is no
 * skip delay between tooltips: moving to the next one waits the full delay again.
 *
 * `memo`: `onControl` renders `Tooltip` again, which must not lead back here.
 */
export const TooltipImpl = memo(function TooltipImpl({
  content,
  side,
  onControl,
}: {
  content: ReactNode;
  side: "top" | "bottom" | "left" | "right";
  onControl: (props: ControlProps) => void;
}) {
  const container = usePortalContainer();
  const [open, setOpen] = useState(false);
  // The control can have had the focus since before this code was here, so Radix heard nothing of it.
  const met = useRef(false);
  const meet = useCallback((control: HTMLElement | null) => {
    if (!control || met.current) return;
    met.current = true;
    if (showsFocus(control)) setOpen(true);
  }, []);
  return (
    <T.Provider delayDuration={500} skipDelayDuration={0}>
      <T.Root open={open} onOpenChange={setOpen}>
        <T.Trigger asChild ref={meet}>
          <Relay onControl={onControl} />
        </T.Trigger>
        <T.Portal container={container}>
          <T.Content className={s.tooltip} side={side} sideOffset={6} collisionPadding={8}>
            {content}
          </T.Content>
        </T.Portal>
      </T.Root>
    </T.Provider>
  );
});
