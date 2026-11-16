// Asks the request editor (UI mode) to show one of its tabs, for example Extractors after an
// extractor was added from the results. An editor that is not on screen picks the request up
// when it next opens.

type Listener = (tab: string) => void;
const listeners = new Set<Listener>();
let pending: string | null = null;

export function showRequestTab(tab: string): void {
  if (listeners.size) { pending = null; listeners.forEach((listener) => listener(tab)); }
  else pending = tab;
}

/** Calls `listener` for every request to show a tab, the one waiting first; returns the way to
 * stop. */
export function onRequestTab(listener: Listener): () => void {
  listeners.add(listener);
  if (pending) { const tab = pending; pending = null; listener(tab); }
  return () => { listeners.delete(listener); };
}
