import { test } from 'node:test';
import assert from 'node:assert/strict';
import { decodeRawSamples, drawSamples, firstAtOrAfter, nearestSample, pixel, rawSamples, samplesCaption } from '../src/lib/raw-samples.ts';
import type { RawPoint } from '../src/lib/backend.ts';

/** The bytes bt-results sends for `points` ([atMs, ms, ok]) of `total` samples. */
function encoded(points: [number, number, boolean][], total: number): ArrayBuffer {
  const base = Math.min(...points.map(([at]) => at));
  const buffer = new ArrayBuffer(24 + 9 * points.length), view = new DataView(buffer);
  view.setUint32(0, points.length, true);
  view.setFloat64(8, base, true);
  view.setFloat64(16, total, true);
  points.forEach(([at, ms, ok], i) => {
    view.setUint32(24 + 4 * i, at - base, true);
    view.setUint32(24 + 4 * points.length + 4 * i, ms, true);
    view.setUint8(24 + 8 * points.length + i, ok ? 1 : 0);
  });
  return buffer;
}

test('the samples of a saved run arrive as columns of completion times, microseconds and outcomes', () => {
  const samples = decodeRawSamples(encoded([[1_700_000_000_000, 4, true], [1_700_000_000_250, 1, false]], 7));
  assert.equal(samples.length, 2);
  assert.deepEqual([...samples.at], [1_700_000_000_000, 1_700_000_000_250]);
  assert.deepEqual([...samples.us], [4000, 1000]);
  assert.deepEqual([...samples.ok], [1, 0]);
  assert.equal(samples.total, 7);
  assert.equal(decodeRawSamples(encoded([], 0)).length, 0);
  assert.throws(() => decodeRawSamples(encoded([[1, 1, true]], 1).slice(0, 30)));
});

test('the caption distinguishes all samples, the live tail and a saved spread', () => {
  const two = rawSamples([[1, 1000, true], [2, 1000, false]]);
  assert.equal(samplesCaption(two, 2), '2 samples');
  assert.equal(samplesCaption(two, 239_434), 'Latest 2 of 239,434 samples');
  // A saved run says how many the period has: a zoom has fewer than the series.
  assert.equal(samplesCaption({ ...two, total: 2 }, 239_434), '2 samples');
  assert.equal(samplesCaption({ ...two, total: 3_000_000 }, 3_000_000), '2 of 3,000,000 samples, spread over the period with its errors and slowest kept');
});

test('a sample is found by its completion time', () => {
  const samples = rawSamples([[10, 1, true], [20, 1, true], [20, 1, true], [30, 1, true]]);
  assert.deepEqual([0, 10, 11, 20, 30, 31].map((ms) => firstAtOrAfter(samples, ms)), [0, 0, 1, 1, 3, 4]);
});

test('the samples of the chart period are drawn as dots, errors over successes', () => {
  const image = { width: 11, height: 11, data: new Uint8ClampedArray(11 * 11 * 4) } as ImageData;
  const [ok, error] = [pixel('#41ae86'), pixel('#e35f61')];
  // Time 0-10 ms across, 0-10 µs up: two samples on the same pixel, one out of range each way.
  const samples = rawSamples([[-1, 5, true], [5, 5, true], [5, 5, false], [5, 11, false], [8, 2, true], [11, 5, false]]);
  drawSamples(image, samples, 0, 10, 0, 10, 1, [ok, error]);
  const pixels = new Uint32Array(image.data.buffer);
  const at = (x: number, y: number) => pixels[(10 - y) * 11 + x];
  assert.equal(at(5, 5), error);
  assert.equal(at(8, 2), ok);
  // Dots of radius 1: the centre and its four neighbours.
  assert.deepEqual([at(9, 2), at(7, 2), at(8, 3), at(8, 1), at(9, 3)], [ok, ok, ok, ok, 0]);
  assert.equal(pixels.filter((p) => p !== 0).length, 10);
  // On a little-endian machine the bytes are red, green, blue and alpha.
  assert.deepEqual([...image.data.slice(((10 - 5) * 11 + 5) * 4, ((10 - 5) * 11 + 5) * 4 + 4)], [0xe3, 0x5f, 0x61, 0xff]);
});

test('the sample under the pointer is the nearest of the period shown, as a search of all of them finds it', () => {
  // Pseudo-random samples over 10 seconds, some outside the period or the response times shown.
  let seed = 7;
  const random = () => (seed = (seed * 1_103_515_245 + 12_345) % 2 ** 31) / 2 ** 31;
  const points: RawPoint[] = Array.from({ length: 5000 }, () => [Math.round(random() * 10_000), Math.round(random() * 50_000), true]);
  points.sort((a, b) => a[0] - b[0]);
  const samples = rawSamples(points);
  const [from, to, bottom, top] = [1000, 9000, 0, 40_000];
  const scaleX = 640 / (to - from), scaleY = 220 / (top - bottom);
  for (let n = 0; n < 200; n++) {
    const px = random() * 640, py = random() * 220;
    let best = -1, distance = Infinity;
    points.forEach(([at, us], i) => {
      if (at < from || at > to || us < bottom || us > top) return;
      const d = ((at - from) * scaleX - px) ** 2 + ((us - bottom) * scaleY - py) ** 2;
      if (d < distance) { best = i; distance = d; }
    });
    const found = nearestSample(samples, from, to, bottom, top, scaleX, scaleY, px, py);
    const d = (i: number) => ((points[i][0] - from) * scaleX - px) ** 2 + ((points[i][1] - bottom) * scaleY - py) ** 2;
    assert.equal(d(found), d(best));
  }
  assert.equal(nearestSample(rawSamples([]), from, to, bottom, top, scaleX, scaleY, 10, 10), -1);
  assert.equal(nearestSample(rawSamples([[500, 10, true]]), from, to, bottom, top, scaleX, scaleY, 0, 0), -1);
});

test('a dot between two pixels is spread over both, so it moves smoothly as the time axis grows', () => {
  const draw = (end: number) => {
    const image = { width: 11, height: 3, data: new Uint8ClampedArray(11 * 3 * 4) } as ImageData;
    drawSamples(image, rawSamples([[50, 1, true]]), 0, end, 0, 2, 0.5, [pixel('#41ae86'), pixel('#e35f61')]);
    return Array.from({ length: 11 }, (_, x) => image.data[(11 + x) * 4 + 3]);
  };
  const centre = (alpha: number[]) => alpha.reduce((sum, a, x) => sum + a * x, 0) / alpha.reduce((sum, a) => sum + a, 0);
  // At 100 ms wide the sample is at 5; at 111 ms at 4.5: half on 4, half on 5.
  assert.deepEqual(draw(100).slice(4, 7), [0, 255, 0]);
  assert.deepEqual(draw(111).slice(3, 7), [0, 128, 128, 0]);
  let previous = Infinity;
  for (let end = 100; end < 140; end++) {
    const at = centre(draw(end));
    assert.ok(at <= previous && Math.abs(at - 500 / end) <= 0.13, `${end}: ${at}`);
    previous = at;
  }
});
