import type { RecentRun, RecentRuns } from "./thresholds";

/** The earlier runs that thresholds and limits can be suggested from. */
export class RunHistory {
  runs = $state.raw<RecentRun[]>([]);
  loading = $state(false);
  error = $state("");
  #turn = 0;
  /** Reads them, again when asked. */
  async load(recent: RecentRuns, test: string) {
    const turn = ++this.#turn;
    this.loading = true;
    this.error = "";
    this.runs = [];
    try {
      const found = await recent(test);
      if (turn === this.#turn) this.runs = found;
    } catch (error) {
      if (turn === this.#turn) this.error = String(error);
    } finally {
      if (turn === this.#turn) this.loading = false;
    }
  }
}
