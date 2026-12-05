/** What the results view has of the chart windows it asked a saved run for: those that
 * came, those still on their way, and the failure of the latest that failed. */
export type WindowsState<T> = { windows: Record<string, T>; pending: ReadonlySet<string>; error: string };

/**
 * The chart windows (a zoomed period at one interval width) the results view shows, each asked
 * of the store once. Windows no longer shown are dropped: an answer to one of them, which
 * may come after the answer to a newer zoom, is ignored, and a window asked for again is
 * asked anew. `changed` gets the whole state whenever it changes.
 */
export class ChartWindows<T> {
  #asked = new Map<string, Promise<T>>();
  #state: WindowsState<T> = { windows: {}, pending: new Set(), error: "" };
  #shown = "";
  #changed: (state: WindowsState<T>) => void;
  constructor(changed: (state: WindowsState<T>) => void) { this.#changed = changed; }

  get state(): WindowsState<T> { return this.#state; }

  /** Shows the windows `wanted` (by key, with how to load one), and only those. */
  show(wanted: ReadonlyMap<string, () => Promise<T>>) {
    let pending = new Set([...this.#state.pending].filter((key) => wanted.has(key)));
    for (const [key, load] of wanted) {
      if (this.#asked.has(key)) continue;
      const request = load();
      this.#asked.set(key, request);
      pending.add(key);
      request.then(
        (data) => this.#answer(key, request, (state) => ({ ...state, windows: { ...state.windows, [key]: data } })),
        (error) => this.#answer(key, request, (state) => ({ ...state, error: String(error) })),
      );
    }
    for (const key of [...this.#asked.keys()]) if (!wanted.has(key)) this.#asked.delete(key);
    const kept = Object.entries(this.#state.windows).filter(([key]) => wanted.has(key));
    const windows = kept.length === Object.keys(this.#state.windows).length ? this.#state.windows : Object.fromEntries(kept);
    if (pending.size === this.#state.pending.size && [...pending].every((key) => this.#state.pending.has(key))) pending = this.#state.pending as Set<string>;
    // Other windows start without the error of the earlier ones.
    const shown = JSON.stringify([...wanted.keys()].sort());
    const error = shown === this.#shown ? this.#state.error : "";
    this.#shown = shown;
    this.#set({ windows, pending, error });
  }

  #answer(key: string, request: Promise<T>, next: (state: WindowsState<T>) => WindowsState<T>) {
    if (this.#asked.get(key) !== request) return;
    const pending = new Set(this.#state.pending);
    pending.delete(key);
    this.#set({ ...next(this.#state), pending });
  }

  #set(state: WindowsState<T>) {
    if (state.windows === this.#state.windows && state.pending === this.#state.pending && state.error === this.#state.error) return;
    this.#state = state;
    this.#changed(state);
  }
}
