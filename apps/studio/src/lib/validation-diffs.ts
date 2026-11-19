import type { Backend, Sample } from "./backend.ts";
import type { Recorded } from "./recorded.ts";

/** One background comparison at a time. A reset abandons reads and results for the old run. */
export class ValidationDiffs {
  private generation = 0;
  private tail = Promise.resolve();
  private worker?: Worker;
  private baseline?: { id: string; recorded: Recorded };
  private cancel?: () => void;

  reset() {
    this.generation++;
    this.cancel?.();
    this.worker?.terminate();
    this.worker = undefined;
    this.baseline = undefined;
    this.tail = Promise.resolve();
  }

  add(api: Backend, plan: string, items: { index: number; sample: Sample }[], publish: (values: [number, number | null][]) => void) {
    if (!items.length) return;
    const generation = this.generation;
    this.tail = this.tail.then(async () => {
      let values: [number, number | null][] = [];
      for (const { index, sample } of items) {
        if (generation !== this.generation) return;
        if (sample.responseImage) continue;
        const id = sample.rec!;
        try {
          const recorded = this.baseline?.id === id ? this.baseline.recorded : await api.recordedRead(plan, id);
          if (generation !== this.generation) return;
          this.baseline = { id, recorded };
          const worker = this.worker ??= new Worker(new URL("./response-diff.worker.ts", import.meta.url), { type: "module" });
          const percent = await new Promise<number | null>((resolve, reject) => {
            this.cancel = () => resolve(null);
            worker.onmessage = e => resolve(e.data);
            worker.onerror = reject;
            worker.postMessage({ recorded, sample: {
              url: null, requestHeaders: null, status: sample.status, responseHeaders: sample.responseHeaders,
              responseBody: sample.responseBody, responseBodyTruncated: sample.responseBodyTruncated,
              responseStats: { decodedBytes: sample.responseStats?.decodedBytes ?? null },
            } });
          });
          if (generation !== this.generation) return;
          this.cancel = undefined;
          values.push([index, percent]);
        } catch { /* A missing or unreadable recording has no comparison. */ }
        if (values.length === 16) { publish(values); values = []; }
      }
      if (generation === this.generation && values.length) publish(values);
    });
  }
}
