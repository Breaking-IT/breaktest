import { test } from 'node:test';
import assert from 'node:assert/strict';
import { latestErrors, connectTime, errorSeries, errorsOfTypes, imageSize, isTransactionError, millisText, nothingPicked, reasonLine, storedScreenshot, typesText } from '../src/lib/run-errors.ts';
import { runSeries } from '../src/lib/live-chart.ts';
import type { RunError } from '../src/lib/backend.ts';

// A failed browser transaction as the results store gives it back: no code and no times, its
// error whole, its page and the hash of its screenshot.
const failedStep: RunError = {
  type: 'sample', kind: 'transaction', ok: false, endMs: 1_800_000_000_000, atUs: 853_315_200_000_000,
  transaction: null, name: 'Sign in', ms: null as unknown as number, connectMs: null, url: 'https://shop.test/login',
  status: 0, errorType: 'Timeout', error: "Timeout 60000ms exceeded.\nCall log:\n  - waiting for locator('[data-test-id=submit]') to be visible\n",
  screenshotHash: 'ab'.repeat(32), sent: 0, received: 0, startMs: 0, requestHeaders: null, responseHeaders: null, responseBody: null,
};
const failedRequest: RunError = {
  type: 'sample', kind: 'request', ok: false, endMs: 1_800_000_000_000, transaction: 'Sign in', name: 'POST /auth/oauth/v2/token',
  ms: 12.5, connectMs: null, url: 'https://shop.test/auth/oauth/v2/token', status: 0, errorType: 'Transport error', error: 'net::ERR_FAILED',
  sent: 0, received: 0, startMs: 0, requestHeaders: null, responseHeaders: null, responseBody: null,
};

test('a failed browser transaction in the error list is named by its transaction, its message the reason', () => {
  assert.equal(isTransactionError(failedStep), true);
  assert.equal(isTransactionError(failedRequest), false);
  assert.equal(failedStep.name, 'Sign in');
  assert.equal(reasonLine(failedStep), 'Timeout 60000ms exceeded.');
  assert.equal(reasonLine(failedRequest), 'net::ERR_FAILED');
  assert.equal(reasonLine({ error: null }), '');
});

test('an error without a time shows a dash, not a crash', () => {
  assert.equal(millisText(failedStep.ms), '—');
  assert.equal(millisText(undefined), '—');
  assert.equal(millisText(12.5), `${(12.5).toLocaleString()} ms`);
});

test('live errors prefer the connection phase and display it at the run precision', () => {
  const responseStats = {
    dnsMs: 1, connectionMs: 7.019, sslMs: 2, reused: false, ttfbMs: 20, receiveMs: 10, totalMs: 30,
    source: null, destination: null, tlsVersion: null, encodedBytes: null, decodedBytes: null, compression: null,
  };
  const error = { ...failedRequest, ms: 30, connectMs: 10.019, responseStats };
  assert.equal(millisText(connectTime(error)), '7 ms');
  assert.equal(millisText(connectTime(error, 'microseconds')), `${(7.019).toLocaleString()} ms`);
  assert.equal(connectTime({ ...error, responseStats: { ...responseStats, connectionMs: 7.999 } }, 'milliseconds'), 7);
  assert.equal(connectTime({ ...error, responseStats: { ...responseStats, connectionMs: 0 } }), 0);
  assert.equal(connectTime({ ...error, responseStats: { ...responseStats, connectionMs: null } }), 10);
});

test('connect time fallback truncates whole milliseconds and distinguishes zero from missing', () => {
  const error = { ...failedRequest, connectMs: 0.875 };
  assert.equal(millisText(connectTime(error)), '0 ms');
  assert.equal(connectTime(error, 'microseconds'), 0.875);
  assert.equal(connectTime({ ...failedRequest, connectMs: 0 }), 0);
  assert.equal(connectTime(failedRequest), null);
  assert.equal(connectTime({ ...failedRequest, connectMs: undefined }), null);
});

test('a stored screenshot gets its size from its header', () => {
  const png = new Uint8Array([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13, 0x49, 0x48, 0x44, 0x52, 0, 0, 5, 0, 0, 0, 2, 0xd0, 8, 6]);
  assert.deepEqual(imageSize(png), [1280, 720]);
  // SOI, an APP0 segment, then SOF0 with height 600 and width 800.
  const jpeg = new Uint8Array([0xff, 0xd8, 0xff, 0xe0, 0, 4, 0, 0, 0xff, 0xc0, 0, 11, 8, 0x02, 0x58, 0x03, 0x20, 1, 1, 0x11, 0]);
  assert.deepEqual(imageSize(jpeg), [800, 600]);
  // WebP, 1280 x 720: lossy (VP8), lossless (VP8L) and extended (VP8X).
  const riff = (chunk: string, body: number[]) => new Uint8Array([...new TextEncoder().encode('RIFF'), 0, 0, 0, 0, ...new TextEncoder().encode('WEBP' + chunk), 0, 0, 0, 0, ...body]);
  assert.deepEqual(imageSize(riff('VP8 ', [0x50, 0x02, 0, 0x9d, 0x01, 0x2a, 0x00, 0x05, 0xd0, 0x02])), [1280, 720]);
  const bits = 1279 + 719 * 2 ** 14;
  assert.deepEqual(imageSize(riff('VP8L', [0x2f, bits & 0xff, (bits >>> 8) & 0xff, (bits >>> 16) & 0xff, (bits >>> 24) & 0xff])), [1280, 720]);
  assert.deepEqual(imageSize(riff('VP8X', [0, 0, 0, 0, 0xff, 0x04, 0, 0xcf, 0x02, 0])), [1280, 720]);
  assert.equal(imageSize(new TextEncoder().encode('GIF89a')), null);
  const base64 = btoa(String.fromCharCode(...jpeg));
  assert.deepEqual(storedScreenshot({ mimeType: 'image/jpeg', base64 }), { mimeType: 'image/jpeg', width: 800, height: 600, size: jpeg.length, base64 });
  assert.equal(storedScreenshot({ mimeType: 'image/png', base64: '%%' }).width, 0, 'not base64: no size, no throw');
});

test('the error list narrows to the series picked in the errors chart, by the same names', () => {
  const http: RunError = { ...failedRequest, name: 'GET /cart', status: 500, errorType: 'HTTP 500', error: 'Internal Server Error' };
  const untyped: RunError = { ...failedRequest, errorType: undefined };
  const errors = [failedStep, failedRequest, http, untyped];
  // The chart's series are named by the ticks' error types, and "Unclassified" for the rest.
  const chart = runSeries([{ type: 'tick', seconds: 1, users: 1, requests: 4, errors: 4,
    rows: [{ kind: 'request', name: 'GET /cart', count: 4, errors: 4, avgMs: 1, maxMs: 1 }], errorTypes: { 'HTTP 500': 1, 'Transport error': 1, Timeout: 1 } }])
    .charts.find((c) => c.key === 'error-types')!.series.map((s) => s.name);
  assert.deepEqual(chart, ['HTTP 500', 'Timeout', 'Transport error', 'Unclassified']);
  assert.deepEqual(errors.map(errorSeries), ['Timeout', 'Transport error', 'HTTP 500', 'Unclassified']);
  for (const name of errors.map(errorSeries)) assert.ok(chart.includes(name), name);
  assert.deepEqual(errorsOfTypes(errors, null), errors);
  assert.deepEqual(errorsOfTypes(errors, ['Timeout']), [failedStep], 'a failed browser transaction by its type');
  assert.deepEqual(errorsOfTypes(errors, ['HTTP 500', 'Unclassified']), [http, untyped]);
  assert.deepEqual(errorsOfTypes(errors, ['DNS']), []);
  // Every series switched off shows nothing, and is not the same as all of them.
  assert.deepEqual(errorsOfTypes(errors, []), []);
  assert.equal(nothingPicked([]), true);
  assert.equal(nothingPicked(null), false);
  assert.equal(nothingPicked(['DNS']), false);
});

test('the error list says which types it shows', () => {
  assert.equal(typesText(['Timeout']), 'Timeout');
  assert.equal(typesText(['Timeout', 'DNS']), 'Timeout and DNS');
  assert.equal(typesText(['Timeout', 'DNS', 'HTTP 500']), 'Timeout, DNS and HTTP 500');
  assert.equal(typesText(['Timeout', 'DNS', 'HTTP 500', 'CORS']), '4 error types');
});

test('a filtered query cannot hide live failures or replace their bodies with stored headers', () => {
  const live = { ...failedRequest, status: 404, responseBody: 'missing asset' };
  const saved = { ...live, responseBody: null };
  assert.deepEqual(latestErrors([live], []), [live]);
  assert.deepEqual(latestErrors([live], [saved]), [live]);
  const earlier = { ...saved, endMs: saved.endMs - 1 };
  assert.deepEqual(latestErrors([live], [saved, saved, earlier]), [live, saved, earlier]);
  assert.deepEqual(latestErrors([live, live], [saved]), [live, live]);
  assert.equal(latestErrors([live], Array(24).fill(earlier)).length, 20);
});

test('the stored copy of a live failure is not listed again when its kind, time or duration differs', () => {
  const custom = { ...failedRequest, kind: 'custom' as const };
  assert.deepEqual(latestErrors([custom], [{ ...failedRequest, endMs: custom.endMs + 40 }]), [custom]);
  const step = { ...failedStep, ms: 60_000 };
  assert.deepEqual(latestErrors([step], [failedStep]), [step]);
  // Another failure of the same request: earlier, much later, or of another duration.
  for (const change of [{ endMs: custom.endMs - 1 }, { endMs: custom.endMs + 5000 }, { ms: 90 }])
    assert.equal(latestErrors([custom], [{ ...failedRequest, ...change }]).length, 2);
  // Each of two failures keeps its own copy.
  const later = { ...custom, endMs: custom.endMs + 40 };
  assert.deepEqual(latestErrors([custom, later], [failedRequest, { ...failedRequest, endMs: later.endMs }]), [later, custom]);
});

test('distinct failures survive live and stored error matching even at identical times', () => {
  const live = { ...failedRequest, status: 404, errorType: 'HTTP 404', error: 'missing',
    requestHeaders: 'X-ID: a', requestBody: 'a', responseHeaders: 'X-ID: a', responseBody: 'first' };
  for (const delay of [0, 500]) {
    for (const field of ['requestHeaders', 'requestBody', 'responseHeaders', 'responseBody', 'error', 'errorType']) {
      const stored = { ...live, endMs: live.endMs + delay, [field]: 'second' };
      const rows = latestErrors([live], [stored]);
      assert.equal(rows.length, 2, field);
      assert.ok(rows.includes(live) && rows.includes(stored));
    }
  }
});

test('a stored copy matches its live failure as the store splits and omits its request', () => {
  const live = { ...failedRequest, requestHeaders: 'POST /pay HTTP/1.1\r\nA: b\r\n', requestBody: '{"x":1}', responseHeaders: '', error: 'boom' };
  // As bt-results splits it: the first CRLF blank line, else the first LF one.
  const store = (text: string) => {
    const at = text.includes('\r\n\r\n') ? '\r\n\r\n' : '\n\n', i = text.indexOf(at);
    return i < 0 ? { requestHeaders: text, requestBody: '' } : { requestHeaders: text.slice(0, i), requestBody: text.slice(i + at.length) };
  };
  for (const requestBody of ['{"x":1}', '--b\r\nContent-Disposition: form-data\r\n\r\nvalue\r\n--b--']) {
    const row = { ...live, requestBody };
    assert.deepEqual(latestErrors([row], [{ ...row, ...store(row.requestHeaders + '\n' + requestBody) }]), [row]);
  }
  // The body left out of the store (`omit_request_body`).
  assert.deepEqual(latestErrors([live], [{ ...live, ...store(live.requestHeaders) }]), [live]);
  assert.equal(latestErrors([live], [{ ...live, ...store(live.requestHeaders + '\n{"x":2}') }]).length, 2);
});

test('a stored HTTP/1.1 failure without a body matches its live row, whose head ends in a blank line', () => {
  const head = 'GET /pay HTTP/1.1\r\nHost: x';
  for (const requestBody of [null, '{"x":1}']) {
    const live = { ...failedRequest, requestHeaders: head + '\r\n\r\n', requestBody };
    const stored = { ...live, endMs: live.endMs + 5, requestHeaders: head, requestBody: '' };
    assert.deepEqual(latestErrors([live], [stored]), [live]);
    assert.equal(latestErrors([live], [{ ...stored, requestHeaders: head + 'y' }]).length, 2);
  }
});

test('matching live errors preserves whitespace in payloads, headers and reasons', () => {
  for (const field of ['requestBody', 'responseBody', 'requestHeaders', 'responseHeaders', 'error']) {
    const live = { ...failedRequest, [field]: '{"sku":"AB 12"}' };
    const stored = { ...live, endMs: live.endMs + 500, [field]: '{"sku":"AB12"}' };
    assert.deepEqual(latestErrors([live], [stored]), [stored, live], field);
  }
});
