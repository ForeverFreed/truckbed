/**
 * Hands a `mutateAsync` promise's outcome to its callbacks even after the calling component
 * unmounted. Per-call `mutate` callbacks are dropped then, which loses toasts and Undo.
 * Without `onError`, the failure is left to whoever renders the mutation's `error`.
 */
export function settle<T>(run: Promise<T>, onSuccess: (data: T) => void, onError: (e: unknown) => void = () => {}) {
  void run.then(onSuccess, onError);
}
