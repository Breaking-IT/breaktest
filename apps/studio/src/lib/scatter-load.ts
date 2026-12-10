import type { RawSamples } from "./raw-samples";

/** What the raw scatter of a saved run shows: the points of the series `key` it has, whether
 * those of its latest selection are still being read, and what to say when it has none. */
export type ScatterState = { points: Map<string, RawSamples>; loading: boolean; message: string };

export const LOADING_SAMPLES = "Loading stored samples…";
export const NO_SAMPLES = "No raw samples are available for this series.";

/**
 * Reads the stored samples of the series (and period) the raw scatter shows. Only the latest
 * selection answers: the points of an earlier zoom, which may arrive after those of a newer
 * one, are dropped. While a new period of the same series loads, the points of the one
 * before stay shown, marked as loading; another series starts empty.
 */
export class ScatterLoader {
  #asked = 0;
  #state: ScatterState = { points: new Map(), loading: false, message: "" };
  #changed: (state: ScatterState) => void;
  constructor(changed: (state: ScatterState) => void) { this.#changed = changed; }

  get state(): ScatterState { return this.#state; }

  /** Shows the series `key` from what `load` reads, or nothing (`key` or `load` null). */
  select(key: string | null, load: (() => Promise<RawSamples>) | null) {
    const asked = ++this.#asked;
    if (!key || !load) return this.#set({ points: new Map(), loading: false, message: "" });
    const kept = this.#state.points.has(key) ? this.#state.points : new Map<string, RawSamples>();
    this.#set({ points: kept, loading: true, message: LOADING_SAMPLES });
    load().then(
      (points) => { if (asked === this.#asked) this.#set({ points: new Map([[key, points]]), loading: false, message: NO_SAMPLES }); },
      (error) => { if (asked === this.#asked) this.#set({ points: new Map(), loading: false, message: String(error) }); },
    );
  }

  #set(state: ScatterState) {
    this.#state = state;
    this.#changed(state);
  }
}
