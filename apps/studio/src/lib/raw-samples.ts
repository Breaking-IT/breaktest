import type { RawPoint } from "./backend.ts";

/**
 * The raw samples of one series the scatter shows, in columns by completion time: when each
 * ended (milliseconds since 1970), its response time (microseconds) and whether it succeeded
 * (1) or failed (0). Columns rather than a point per sample keep a few million samples to
 * some tens of megabytes.
 */
export type RawSamples = {
  length: number;
  at: Float64Array;
  us: Float64Array;
  ok: Uint8Array;
  /** The samples of the series in the period read, when the store said: more than `length`
   * when it sent a subset spread over the period, with its errors and slowest samples. */
  total?: number;
};

export const NO_RAW_SAMPLES: RawSamples = rawSamples([]);

/** Reads the samples a saved run sends (`Scatter::to_bytes` in bt-results). */
export function decodeRawSamples(buffer: ArrayBuffer): RawSamples {
  const header = new DataView(buffer, 0, 24);
  const length = header.getUint32(0, true), base = header.getFloat64(8, true), total = header.getFloat64(16, true);
  if (buffer.byteLength !== 24 + 9 * length) throw new Error("Unexpected raw sample data");
  const offsets = new Uint32Array(buffer, 24, length), ms = new Uint32Array(buffer, 24 + 4 * length, length);
  const at = new Float64Array(length), us = new Float64Array(length);
  for (let i = 0; i < length; i++) { at[i] = base + offsets[i]; us[i] = ms[i] * 1000; }
  return { length, at, us, ok: new Uint8Array(buffer.slice(24 + 8 * length)), total };
}

/** The columns of points of a live run, which come as one array per sample. */
export function rawSamples(points: RawPoint[]): RawSamples {
  const length = points.length, at = new Float64Array(length), us = new Float64Array(length), ok = new Uint8Array(length);
  for (let i = 0; i < length; i++) {
    const point = points[i];
    at[i] = point[0]; us[i] = point[1]; ok[i] = point[2] === false ? 0 : 1;
  }
  return { length, at, us, ok };
}

/** The first sample that ended at or after `ms`, of samples by completion time. */
export function firstAtOrAfter(samples: RawSamples, ms: number): number {
  const { at } = samples;
  let lo = 0, hi = samples.length;
  while (lo < hi) {
    const mid = (lo + hi) >>> 1;
    if (at[mid] < ms) lo = mid + 1; else hi = mid;
  }
  return lo;
}

/**
 * The sample nearest to the pointer at `px`, `py` (pixels from the plot's left and bottom), of
 * those ending from `from` to `to` (ms) with response times from `bottom` to `top` (µs), drawn
 * at `scaleX` pixels per millisecond and `scaleY` per microsecond: its index, or -1. It looks
 * outwards from the pointer's time and stops once samples are further away in time alone.
 */
export function nearestSample(samples: RawSamples, from: number, to: number, bottom: number, top: number, scaleX: number, scaleY: number, px: number, py: number): number {
  const { at, us } = samples;
  const first = firstAtOrAfter(samples, from), end = firstAtOrAfter(samples, to + 1e-9);
  const middle = Math.min(Math.max(firstAtOrAfter(samples, from + px / scaleX), first), end);
  let best = -1, distance = Infinity;
  const visit = (i: number) => {
    const dx = (at[i] - from) * scaleX - px;
    if (dx * dx > distance) return false;
    if (us[i] >= bottom && us[i] <= top) {
      const dy = (us[i] - bottom) * scaleY - py, d = dx * dx + dy * dy;
      if (d < distance) { best = i; distance = d; }
    }
    return true;
  };
  for (let i = middle; i < end && visit(i); i++);
  for (let i = middle - 1; i >= first && visit(i); i--);
  return best;
}

/** What the scatter's caption says of the samples it shows of `total`. */
export function samplesCaption(samples: RawSamples, total: number): string {
  const all = samples.total ?? Math.max(samples.length, total);
  if (samples.length >= all) return `${all.toLocaleString()} ${all === 1 ? "sample" : "samples"}`;
  const shown = `${samples.length.toLocaleString()} of ${all.toLocaleString()} samples`;
  return samples.total === undefined ? `Latest ${shown}` : `${shown}, spread over the period with its errors and slowest kept`;
}

/**
 * Draws the samples as dots of `radius` device pixels into `image`: those ending from `from`
 * to `to` (ms) with response times from `bottom` to `top` (µs), successes first so errors stay
 * on top. Each pixel is stamped once, however many samples fall on it, so a few million
 * samples draw in tens of milliseconds.
 */
export function drawSamples(image: ImageData, samples: RawSamples, from: number, to: number, bottom: number, top: number, radius: number, colors: [ok: number, error: number]) {
  const { width, height } = image;
  if (!width || !height || to <= from || top <= bottom) return;
  // 1 for a success, 2 for an error at each pixel.
  const hits = new Uint8Array(width * height);
  const scaleX = (width - 1) / (to - from), scaleY = (height - 1) / (top - bottom);
  const { at, us, ok, length } = samples;
  for (let i = firstAtOrAfter(samples, from); i < length && at[i] <= to; i++) {
    const v = us[i];
    if (v < bottom || v > top) continue;
    const cell = Math.round((height - 1) - (v - bottom) * scaleY) * width + Math.round((at[i] - from) * scaleX);
    hits[cell] |= ok[i] ? 1 : 2;
  }
  const pixels = new Uint32Array(image.data.buffer);
  const r = Math.max(0.5, radius), reach = Math.ceil(r - 0.5), r2 = r * r;
  const disc: number[] = [];
  for (let dy = -reach; dy <= reach; dy++) for (let dx = -reach; dx <= reach; dx++) if (dx * dx + dy * dy <= r2) disc.push(dx, dy);
  for (const [bit, color] of [[1, colors[0]], [2, colors[1]]]) {
    for (let cell = 0; cell < hits.length; cell++) {
      if (!(hits[cell] & bit)) continue;
      const cx = cell % width, cy = (cell - cx) / width;
      for (let k = 0; k < disc.length; k += 2) {
        const x = cx + disc[k], y = cy + disc[k + 1];
        if (x >= 0 && x < width && y >= 0 && y < height) pixels[y * width + x] = color;
      }
    }
  }
}

/** An opaque `#rrggbb` color as a pixel of an `ImageData` on a little-endian machine. */
export function pixel(hex: string): number {
  const v = parseInt(hex.slice(1), 16);
  return (0xff << 24 | (v & 0xff) << 16 | (v & 0xff00) | (v >> 16 & 0xff)) >>> 0;
}
