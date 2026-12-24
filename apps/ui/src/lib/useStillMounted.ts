import { useEffect, useRef } from "react";

/**
 * Whether the component is still on the page, for when something slow it started ends. A dialog
 * closed meanwhile can't show that its request failed (a toast has to), and mustn't close the
 * dialog opened since.
 */
export function useStillMounted(): () => boolean {
  const mounted = useRef(false);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);
  return () => mounted.current;
}
