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

/** Places a dot can have across one pixel. A live chart squeezes its past as time goes on: on
 * whole pixels alone each dot would jump at a moment of its own, and the dots seem to tremble.
 * Many samples cost more to place finely; more than a live chart keeps do not move. */
const phasesOf = (samples: number) => samples <= 60_000 ? 4 : samples <= 250_000 ? 2 : 1;

/**
 * Draws the samples as dots of `radius` device pixels into `image`: those ending from `from`
 * to `to` (ms) with response times from `bottom` to `top` (µs), successes first so errors stay
 * on top. Dots move in parts of a pixel along the time axis (`phasesOf`), with their edges blended. Each
 * place is stamped once, however many samples fall on it, so a few million samples draw in
 * tens of milliseconds.
 */
export function drawSamples(image: ImageData, samples: RawSamples, from: number, to: number, bottom: number, top: number, radius: number, colors: [ok: number, error: number]) {
  const { width, height } = image;
  if (!width || !height || to <= from || top <= bottom) return;
  // 1 for a success, 2 for an error at each place.
  const phases = phasesOf(samples.length);
  const stride = (width - 1) * phases + 1;
  const hits = new Uint8Array(stride * height);
  const scaleX = (stride - 1) / (to - from), scaleY = (height - 1) / (top - bottom);
  const { at, us, ok, length } = samples;
  let seen = 0;
  for (let i = firstAtOrAfter(samples, from); i < length && at[i] <= to; i++) {
    const v = us[i];
    if (v < bottom || v > top) continue;
    const bit = ok[i] ? 1 : 2;
    hits[Math.round((height - 1) - (v - bottom) * scaleY) * stride + Math.round((at[i] - from) * scaleX)] |= bit;
    seen |= bit;
  }
  const pixels = new Uint32Array(image.data.buffer);
  const r = Math.max(0.5, radius), reach = Math.ceil(r - 0.5);
  // How far each row of a dot reaches either side of its middle pixel.
  const rows: number[] = [];
  for (let dy = -reach; dy <= reach; dy++) rows.push(Math.floor(Math.sqrt(Math.max(0, r * r - dy * dy))));
  for (const [bit, color] of [[1, colors[0]], [2, colors[1]]]) {
    if (!(seen & bit)) continue;
    for (let y0 = 0, cell = 0; y0 < height; y0++) for (let place = 0; place < stride; place++, cell++) {
      if (!(hits[cell] & bit)) continue;
      const phase = place % phases, cx = (place - phase) / phases;
      for (let k = 0; k < rows.length; k++) {
        const y = y0 + k - reach;
        if (y < 0 || y >= height) continue;
        const line = y * width, left = cx - rows[k], right = cx + rows[k];
        if (phase && left >= 0) pixels[line + left] = blend(pixels[line + left], color, 1 - phase / phases);
        for (let x = Math.max(0, phase ? left + 1 : left); x <= right && x < width; x++) pixels[line + x] = color;
        if (phase && right + 1 < width) pixels[line + right + 1] = blend(pixels[line + right + 1], color, phase / phases);
      }
    }
  }
}

/** `color` covering a part of a pixel: over what is drawn there, or as its opacity where nothing is. */
function blend(under: number, color: number, part: number): number {
  const alpha = under >>> 24;
  // The same color: only its cover can grow.
  if (!alpha || ((under ^ color) & 0xffffff) === 0) return (Math.max(alpha, Math.round(255 * part)) << 24 | (color & 0xffffff)) >>> 0;
  const mix = (shift: number) => Math.round((under >>> shift & 255) * (1 - part) + (color >>> shift & 255) * part) << shift;
  return (Math.max(alpha, Math.round(255 * part)) << 24 | mix(16) | mix(8) | mix(0)) >>> 0;
}

/** An opaque `#rrggbb` color as a pixel of an `ImageData` on a little-endian machine. */
export function pixel(hex: string): number {
  const v = parseInt(hex.slice(1), 16);
  return (0xff << 24 | (v & 0xff) << 16 | (v & 0xff00) | (v >> 16 & 0xff)) >>> 0;
}
