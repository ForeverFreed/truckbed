import { useEffect, useEffectEvent, useState } from "react";

type DraftOptions = {
  /** Commit only once the field has been left alone this long (search-as-you-type). */
  delay?: number;
  /** Commit the text without the spaces around it; the draft keeps them. */
  trim?: boolean;
};

/**
 * A text field's value when the source of truth is somewhere slow, like the URL. A controlled
 * input bound straight to the URL loses keystrokes on a busy device: React puts the old value
 * back before the URL catches up, and the next key lands on it. The draft updates at once and
 * every change goes to `commit`, right away or after `delay`; values that come back from those
 * commits are ignored, any other change of `value` (Back, Clear, a link, another tab) replaces
 * the draft and drops a commit that was still waiting.
 */
export function useDraft(value: string, commit: (v: string) => void, { delay = 0, trim = false }: DraftOptions = {}): [string, (v: string) => void] {
  const [draft, setDraft] = useState(value);
  const [seen, setSeen] = useState(value);
  const [pending, setPending] = useState<string[]>([]);
  const [waiting, setWaiting] = useState<string | null>(null);
  if (value !== seen) {
    setSeen(value);
    const i = pending.indexOf(value);
    if (i >= 0) setPending(pending.slice(i + 1));
    else {
      setDraft(value);
      setPending([]);
      setWaiting(null);
    }
  }
  const send = (v: string) => {
    setPending((p) => [...p, v]);
    commit(v);
  };
  const sendWaiting = useEffectEvent(() => {
    if (waiting === null) return;
    setWaiting(null);
    // Typed and undone again: the value is already there, or already on its way.
    if (waiting !== (pending.length ? pending[pending.length - 1] : value)) send(waiting);
  });
  useEffect(() => {
    if (waiting === null) return;
    const timer = window.setTimeout(() => sendWaiting(), delay);
    return () => window.clearTimeout(timer);
  }, [waiting, delay]);
  const change = (v: string) => {
    setDraft(v);
    const out = trim ? v.trim() : v;
    if (delay > 0) setWaiting(out);
    else send(out);
  };
  return [draft, change];
}
