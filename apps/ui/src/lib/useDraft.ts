import { useState } from "react";

/**
 * A text field's value when the source of truth is somewhere slow, like the URL. A controlled
 * input bound straight to the URL loses keystrokes on a busy device: React puts the old value
 * back before the URL catches up, and the next key lands on it. The draft updates at once and
 * every change still goes to `commit`; values that come back from those commits are ignored,
 * any other change of `value` (Back, Clear, another tab) replaces the draft.
 */
export function useDraft(value: string, commit: (v: string) => void): [string, (v: string) => void] {
  const [draft, setDraft] = useState(value);
  const [seen, setSeen] = useState(value);
  const [pending, setPending] = useState<string[]>([]);
  if (value !== seen) {
    setSeen(value);
    const i = pending.indexOf(value);
    if (i >= 0) setPending(pending.slice(i + 1));
    else {
      setDraft(value);
      setPending([]);
    }
  }
  const change = (v: string) => {
    setDraft(v);
    setPending((p) => [...p, v]);
    commit(v);
  };
  return [draft, change];
}
