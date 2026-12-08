// TODO(ai-review): review for style and correctness

/// Lets an explicit download skip the downloads drawer's show delay.
/// Expires so a click that queued nothing can't skip the delay of a later implicit fetch.

const SIGNAL_TTL_MS = 5000;

let showImmediatelyUntil = 0;
const listeners = new Set<() => void>();

export function markShowImmediately(): void {
  showImmediatelyUntil = performance.now() + SIGNAL_TTL_MS;
  for (const l of listeners) l();
}

export function consumeShowImmediately(): boolean {
  const v = performance.now() < showImmediatelyUntil;
  showImmediatelyUntil = 0;
  return v;
}

export function subscribeShowImmediately(cb: () => void): () => void {
  listeners.add(cb);
  return () => listeners.delete(cb);
}
