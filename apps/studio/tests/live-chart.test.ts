import test from 'node:test';
import assert from 'node:assert/strict';
import { shownTime, lineUntil, xDomain, yTarget, easeTop, polyline, moving, WINDOW_SECONDS } from '../src/lib/live-chart.ts';

const reports = [{ t: 1, v: 10 }, { t: 2, v: 20 }, { t: 3, v: 40 }];

test('the drawn time runs from the report before the newest to the newest over one interval', () => {
  assert.equal(shownTime(reports, 1000, 1000), 2);
  assert.equal(shownTime(reports, 1000, 1500), 2.5);
  assert.equal(shownTime(reports, 1000, 2000), 3);
  // A late report: the line waits at the newest one rather than running ahead.
  assert.equal(shownTime(reports, 1000, 9000), 3);
  assert.equal(shownTime([], 0, 500), 0);
  assert.equal(shownTime([{ t: 1, v: 5 }], 0, 500), 0.5);
});

test('the line ends at the drawn time, its newest value eased in between two reports', () => {
  assert.deepEqual(lineUntil(reports, 2), [{ t: 1, v: 10 }, { t: 2, v: 20 }]);
  const half = lineUntil(reports, 2.5);
  assert.equal(half.length, 3);
  assert.equal(half[2].t, 2.5);
  assert.ok(half[2].v > 30 && half[2].v < 40, 'eased: past the middle at half time');
  assert.deepEqual(lineUntil(reports, 3), reports);
  // Moving smoothly: small steps in time give small steps in value.
  let previous = lineUntil(reports, 2).at(-1)!.v;
  for (let t = 2.02; t <= 3; t += 0.02) {
    const v = lineUntil(reports, t).at(-1)!.v;
    assert.ok(v >= previous && v - previous < 2, `at ${t}: ${previous} → ${v}`);
    previous = v;
  }
});

test('the x axis is a window that scrolls with the run, and the whole run once it ended', () => {
  assert.deepEqual(xDomain(30, true), [0, WINDOW_SECONDS]);
  assert.deepEqual(xDomain(WINDOW_SECONDS + 10.5, true), [10.5, WINDOW_SECONDS + 10.5]);
  assert.deepEqual(xDomain(300, false), [0, 300]);
});

test('the y axis follows the highest value in view, smoothly', () => {
  const line = [{ t: 0, v: 500 }, { t: 5, v: 10 }, { t: 10, v: 20 }];
  assert.equal(yTarget(line, 0), 500);
  assert.equal(yTarget(line, 6), 20, 'values out of view do not count, except the one the line comes from');
  assert.equal(yTarget(line, 4), 500);
  assert.equal(easeTop(0, 80, 16), 80);
  const next = easeTop(100, 200, 16);
  assert.ok(next > 100 && next < 110);
  assert.ok(Math.abs(easeTop(100, 200, 5000) - 200) < 0.01);
});

test('polyline draws what is in view in the box', () => {
  assert.equal(polyline([{ t: 0, v: 0 }, { t: 10, v: 10 }], [0, 10], 10, 400, 70), '0.0,68.0 400.0,4.0');
  const scrolled = polyline([{ t: 0, v: 1 }, { t: 1, v: 1 }, { t: 5, v: 1 }, { t: 9, v: 1 }], [4, 8], 2, 400, 70);
  assert.equal(scrolled.split(' ').length, 3, 'the point before the window, the one in it, the one after');
});

test('the chart idles once the line reached the newest report and the axis settled', () => {
  const points = [{ t: 1, v: 10 }, { t: 2, v: 20 }];
  assert.equal(moving(points, 1.5, 22, 22), true, 'the line still grows toward the newest report');
  assert.equal(moving(points, 2, 15, 22), true, 'the y axis still eases');
  assert.equal(moving(points, 2, 22, 22), false, 'nothing changes on screen until the next report');
  let top = 15, frames = 0;
  while (moving(points, 2, top, 22) && frames < 1000) { top = easeTop(top, 22, 16); frames++; }
  assert.ok(frames < 200, `settles after ${frames} frames`);
  assert.equal(moving([], 0, 1, 1), false);
});
