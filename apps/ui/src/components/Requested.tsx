import { Suspense, type ReactNode } from "react";
import { sayPartMissing } from "@/lib/chunkErrors";
import { Optional } from "./Boundary";

/**
 * Around a deferred piece of a page that the viewer asked for, such as a dialog from a menu
 * (DESIGN.md §9, part of the shell missing). Where its code can't be loaded any more, a toast says
 * so and offers Reload, `onGone` takes the piece away again, and the page stays as it is.
 */
export function Requested({ onGone, children }: { onGone: () => void; children: ReactNode }) {
  const gone = () => {
    onGone();
    sayPartMissing();
  };
  return (
    <Optional onFailed={gone}>
      <Suspense fallback={null}>{children}</Suspense>
    </Optional>
  );
}
