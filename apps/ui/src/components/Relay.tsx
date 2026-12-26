import { useLayoutEffect } from "react";
import type { ControlProps } from "./Tooltip";

/**
 * Stands in for a control as a Radix trigger's child, and hands what Radix gives it to the real one.
 * For a trigger whose code loads after its control: the control renders outside the deferred part, so
 * it is the same element before and after the code arrives (`Tooltip`, `AccountButton`).
 */
export function Relay({ onControl, ...props }: ControlProps & { onControl: (props: ControlProps) => void }) {
  useLayoutEffect(() => onControl(props), [onControl, props]);
  return null;
}
