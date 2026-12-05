// A validation that takes its time, for the browser preview: transactions of a few requests
// that arrive one after the other, some of them failing, so the validation window can be
// worked on without the engine (`?stream=<requests>`, and with `?large=<requests>`). With
// `browser` (`?stream=<requests>&browser`) it is a browser flow's: page loads with resource
// types, a 304 revalidation, requests that finish after their transaction, page-load marks, page
// metrics (FCP, LCP, DOMContentLoaded, Load, CLS of each page load, the INP of a click without
// a navigation), a screenshot of each transaction, requests blocked and ignored by the browser
// settings (counted on their transaction, no rows) and a failed one. With `filmstrip` (the
// validation's Filmstrip option) the pages' frames as the engine sends them with `--filmstrip`.
// `&big=<MB>` the first flow starts with responses of about that size: JSON on one line, a
// script on one line, and a binary file as the engine hands it over (decoded as text).

import type { EngineEvent, Sample, Screenshot } from "./backend.ts";

export type StreamOptions = { requests: number; stopOnError: boolean; thinkTime: boolean; browser?: boolean; bigMb?: number; filmstrip?: boolean };

/** What a page of the shop shows as it loads, step by step (0 blank … 4 complete, 5 with an item
 * in the cart, 6 the gallery): drawn on a canvas where there is one, else the same small JPEG. */
function shopFrame(step: number): { image: string; width: number; height: number } {
  const width = 480, height = 270;
  const canvas = typeof document !== "undefined" ? document.createElement("canvas") : null;
  const g = canvas?.getContext("2d");
  if (!canvas || !g) return { image: PAGE_JPEG, width: 160, height: 90 };
  canvas.width = width; canvas.height = height;
  g.fillStyle = "#fff"; g.fillRect(0, 0, width, height);
  if (step >= 1) { g.fillStyle = "#1e293b"; g.fillRect(0, 0, width, 34); g.fillStyle = "#fff"; g.font = "bold 15px sans-serif"; g.fillText("Shop", 14, 22); }
  if (step >= 2) { g.fillStyle = "#0f172a"; g.font = "bold 22px sans-serif"; g.fillText(step >= 6 ? "Gallery" : "Products", 14, 70); g.fillStyle = "#64748b"; g.font = "13px sans-serif"; g.fillText("Autumn sale until 30 November", 14, 92); }
  if (step >= 3 && step < 6) { const hero = g.createLinearGradient(14, 104, 466, 190); hero.addColorStop(0, "#f59e0b"); hero.addColorStop(1, "#ec4899"); g.fillStyle = hero; g.fillRect(14, 104, 452, 86); }
  if (step >= 4) for (let i = 0; i < (step >= 6 ? 8 : 4); i++) { g.fillStyle = ["#38bdf8", "#34d399", "#a78bfa", "#f472b6"][i % 4]; g.fillRect(14 + (i % 4) * 116, step >= 6 ? 104 + Math.floor(i / 4) * 80 : 200, 104, step >= 6 ? 72 : 56); }
  if (step === 5) { g.fillStyle = "#ef4444"; g.beginPath(); g.arc(452, 17, 10, 0, Math.PI * 2); g.fill(); g.fillStyle = "#fff"; g.font = "bold 12px sans-serif"; g.fillText("1", 448, 21); }
  return { image: canvas.toDataURL("image/jpeg", 0.6).split(",")[1], width, height };
}

/** The events of a validation of about `requests` requests, in order. Every seventh
 * transaction has a failing request; with `stopOnError` the first failure ends that flow. */
export function validationEvents(options: StreamOptions): EngineEvent[] {
  if (options.browser) return browserEvents(options);
  const events: EngineEvent[] = [{ type: "phase", message: "Connecting…" }];
  const flows = ["Browse", "Checkout"];
  const epoch = Date.now();
  let clock = 0, made = 0, transaction = 0, errors = 0;
  const request = (name: string, ok: boolean, group: { id: string; name: string; start: number } | null): Sample => {
    const ms = 4 + ((made * 7) % 23);
    const sample: Sample = {
      type: "sample", kind: "request", name, ok, status: ok ? 200 : 500, ms, startMs: clock, startEpochMs: epoch + clock, sent: 120, received: 300 + (made % 9) * 40,
      transaction: group?.name ?? null, transactionId: group?.id ?? null, transactionStartMs: group?.start ?? null, error: ok ? null : "status 500",
      url: `http://localhost:8080/api/${name.toLowerCase().replace(/\s+/g, "-")}`, protocol: "HTTP/1.1",
      requestHeaders: `GET /api/${made} HTTP/1.1\r\nhost: localhost:8080\r\naccept: application/json\r\n\r\n`, requestBody: null,
      responseHeaders: `${ok ? "HTTP/1.1 200 OK" : "HTTP/1.1 500 Internal Server Error"}\r\ncontent-type: application/json\r\n\r\n`,
      responseBody: ok ? `{"ok":true,"item":${made}}` : '{"error":"boom"}',
      responseStats: { dnsMs: null, connectionMs: null, sslMs: null, source: "127.0.0.1:53000", destination: "127.0.0.1:8080", tlsVersion: null, reused: true, ttfbMs: ms * 0.7, waitMs: ms * 0.7, gapMs: 0, receiveMs: ms * 0.3, totalMs: ms, overheadMs: 0.2, encodedBytes: 26, decodedBytes: 26, compression: null },
      variables: [{ name: "item", value: String(made), changed: true }],
    };
    made++;
    clock += ms + (options.thinkTime ? 250 : 1);
    return sample;
  };
  const share = Math.ceil(options.requests / flows.length);
  flowLoop: for (const [index, name] of flows.entries()) {
    const count = Math.min(share, options.requests - index * share);
    if (count <= 0) break;
    events.push({ type: "flow", name });
    if (index === 0 && options.bigMb) {
      const size = options.bigMb * 1_000_000;
      const fill = (unit: (i: number) => string) => { const parts: string[] = []; for (let i = 0, n = 0; n < size; i++) { const part = unit(i); parts.push(part); n += part.length; } return parts; };
      let seed = 7;
      const bytes = () => { let out = ""; for (let i = 0; i < 64; i++) { seed = (seed * 1103515245 + 12345) & 0x7fffffff; const c = seed % 256; out += c > 127 || c === 0 ? "\ufffd" : String.fromCharCode(c); } return out; };
      for (const [name, type, body] of [
        ["Big JSON", "application/json", `[${fill((i) => `{"id":${i},"name":"item ${i}","tags":["a","b"],"price":${i % 97}.5}`).join(",")}]`],
        ["Big script", "application/javascript", fill((i) => `function f${i}(a,b){return a+b*${i}}`).join(";")],
        ["Font file", "font/woff2", fill(bytes).join("")],
      ] as const) {
        events.push({ type: "requestStart", name });
        const sample = request(name, true, null);
        events.push({ ...sample, received: body.length, responseBody: body, responseBodyTruncated: false, responseHeaders: `HTTP/1.1 200 OK\r\ncontent-type: ${type}\r\n\r\n`, responseStats: { ...sample.responseStats!, encodedBytes: body.length, decodedBytes: body.length } });
      }
    }
    // Each flow: a share of the requests in transactions, then two requests outside any.
    const until = made + count;
    while (made < until - 2) {
      transaction++;
      const group = { id: `tx-${transaction}`, name: `Step ${transaction}`, start: clock };
      const size = Math.min(2 + (transaction % 4), until - 2 - made);
      let ok = true;
      let sent = 0, received = 0;
      for (let i = 0; i < size; i++) {
        const name = `Request ${made + 1}`;
        const passes = !(transaction % 7 === 0 && i === 1);
        events.push({ type: "requestStart", name });
        const sample = request(name, passes, group);
        sent += sample.sent; received += sample.received;
        events.push(sample);
        if (!passes) { ok = false; errors++; if (options.stopOnError) break; }
      }
      events.push({ type: "sample", kind: "transaction", name: group.name, ok, status: 0, ms: clock - group.start, startMs: group.start, startEpochMs: epoch + group.start, sent, received, transaction: null, transactionId: group.id, error: ok ? null : "a request failed", url: null, requestHeaders: null, responseHeaders: null, responseBody: null });
      if (!ok && options.stopOnError) continue flowLoop;
    }
    while (made < until) {
      const name = `Request ${made + 1}`;
      events.push({ type: "requestStart", name });
      events.push(request(name, true, null));
    }
  }
  events.push({ type: "summary", seconds: clock / 1000, requests: made, errors, rows: [], startupMs: 2.1 });
  return events;
}

// Two small JPEGs of a page (160×90): one as it passed, one showing an error.
const PAGE_JPEG = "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";
const ERROR_JPEG = "/9j/4AAQSkZJRgABAQAASABIAAD/4QCARXhpZgAATU0AKgAAAAgABAEaAAUAAAABAAAAPgEbAAUAAAABAAAARgEoAAMAAAABAAIAAIdpAAQAAAABAAAATgAAAAAAAABIAAAAAQAAAEgAAAABAAOgAQADAAAAAQABAACgAgAEAAAAAQAAAKCgAwAEAAAAAQAAAFoAAAAA/+0AOFBob3Rvc2hvcCAzLjAAOEJJTQQEAAAAAAAAOEJJTQQlAAAAAAAQ1B2M2Y8AsgTpgAmY7PhCfv/AABEIAFoAoAMBIgACEQEDEQH/xAAfAAABBQEBAQEBAQAAAAAAAAAAAQIDBAUGBwgJCgv/xAC1EAACAQMDAgQDBQUEBAAAAX0BAgMABBEFEiExQQYTUWEHInEUMoGRoQgjQrHBFVLR8CQzYnKCCQoWFxgZGiUmJygpKjQ1Njc4OTpDREVGR0hJSlNUVVZXWFlaY2RlZmdoaWpzdHV2d3h5eoOEhYaHiImKkpOUlZaXmJmaoqOkpaanqKmqsrO0tba3uLm6wsPExcbHyMnK0tPU1dbX2Nna4eLj5OXm5+jp6vHy8/T19vf4+fr/xAAfAQADAQEBAQEBAQEBAAAAAAAAAQIDBAUGBwgJCgv/xAC1EQACAQIEBAMEBwUEBAABAncAAQIDEQQFITEGEkFRB2FxEyIygQgUQpGhscEJIzNS8BVictEKFiQ04SXxFxgZGiYnKCkqNTY3ODk6Q0RFRkdISUpTVFVWV1hZWmNkZWZnaGlqc3R1dnd4eXqCg4SFhoeIiYqSk5SVlpeYmZqio6Slpqeoqaqys7S1tre4ubrCw8TFxsfIycrS09TV1tfY2dri4+Tl5ufo6ery8/T19vf4+fr/2wBDAAQEBAQEBAYEBAYJBgYGCQwJCQkJDA8MDAwMDA8SDw8PDw8PEhISEhISEhIVFRUVFRUZGRkZGRwcHBwcHBwcHBz/2wBDAQQFBQcHBwwHBwwdFBAUHR0dHR0dHR0dHR0dHR0dHR0dHR0dHR0dHR0dHR0dHR0dHR0dHR0dHR0dHR0dHR0dHR3/3QAEAAr/2gAMAwEAAhEDEQA/AOFor6X/AOGdv+pg/wDJT/7dR/wzt/1MH/kp/wDbq/Vv7dwH/Pz8Jf5HwH9k4v8Ak/Ff5nzRRX0v/wAM7f8AUwf+Sn/26j/hnb/qYP8AyU/+3Uf27gP+fn4S/wAg/snF/wAn4r/M+aKK+l/+Gdv+pg/8lP8A7dR/wzt/1MH/AJKf/bqP7dwH/Pz8Jf5B/ZOL/k/Ff5nzRRX0v/wzt/1MH/kp/wDbqP8Ahnb/AKmD/wAlP/t1H9u4D/n5+Ev8g/snF/yfiv8AM+aKK+l/+Gdv+pg/8lP/ALdR/wAM7f8AUwf+Sn/26j+3cB/z8/CX+Qf2Ti/5PxX+Z80UV9L/APDO3/Uwf+Sn/wBuo/4Z2/6mD/yU/wDt1H9u4D/n5+Ev8g/snF/yfiv8z5oor6X/AOGdv+pg/wDJT/7dR/wzt/1MH/kp/wDbqP7dwH/Pz8Jf5B/ZOL/k/Ff5nzRRX0v/AMM7f9TB/wCSn/26j/hnb/qYP/JT/wC3Uf27gP8An5+Ev8g/snF/yfiv8z5oor6X/wCGdv8AqYP/ACU/+3Uf8M7f9TB/5Kf/AG6j+3cB/wA/Pwl/kH9k4v8Ak/Ff5nzRRX0v/wAM7f8AUwf+Sn/26j/hnb/qYP8AyU/+3Uf27gP+fn4S/wAg/snF/wAn4r/M/9D70r5x8e/tAf8ACEeLL7wx/YP237F5X777V5e7zIkk+75LYxux949M19HV84+Pf2f/APhN/Fl94n/t77F9t8r9z9l8zb5cSR/e85c525+6OuKqNuoHIf8ADVf/AFK//k7/APc9H/DVf/Ur/wDk7/8Ac9H/AAyp/wBTR/5Jf/dFH/DKn/U0f+SX/wB0VfuC1D/hqv8A6lf/AMnf/uej/hqv/qV//J3/AO56P+GVP+po/wDJL/7oo/4ZU/6mj/yS/wDuij3A1D/hqv8A6lf/AMnf/uej/hqv/qV//J3/AO56P+GVP+po/wDJL/7oo/4ZU/6mj/yS/wDuij3A1D/hqv8A6lf/AMnf/uej/hqv/qV//J3/AO56P+GVP+po/wDJL/7oo/4ZU/6mj/yS/wDuij3A1D/hqv8A6lf/AMnf/uevo7wF4r/4TfwnY+J/sv2L7b5v7nf5m3y5Xj+9tXOdufujrivnH/hlT/qaP/JL/wC6K+jvAXhT/hCPCdj4Y+1fbfsXm/vtnl7vMleT7u5sY3Y+8emamXL0A6+iiioGFFFFABRRRQAUUUUAf//R+9Kwb3W/sdy9v5O/ZjndjqAemD61vVwetf8AISm/4D/6CKibaWh1YaEZzakjU/4ST/p3/wDH/wD7Gj/hJP8Ap3/8f/8Asa5eiseeR6P1al2Oo/4ST/p3/wDH/wD7Gj/hJP8Ap3/8f/8Asa5eijnkH1al2O803Uv7Q8z935fl475znPsPSjUtS/s/y/3fmeZnvjGMex9ay/Df/Lx/wD/2ajxJ/wAu/wDwP/2WteZ8tzi9lH2/JbT/AIAf8JJ/07/+P/8A2NH/AAkn/Tv/AOP/AP2NcvRWXPI7fq1LsdR/wkn/AE7/APj/AP8AY0f8JJ/07/8Aj/8A9jXL0Uc8g+rUuxgfEzxV4l0/QzrPh2+/s37F/rY/Kjm87zHRF+aRTs2ZJ4Bzn2rxrwx8TPiX4j1y20b+3/s/2jf+8+y2742Iz/d2DOduOte4a14a/wCEv0ybw79p+yfa9v73Z5m3y2En3dy5ztx1HWuW0X4I/wDCIanD4i/tr7X9k3fuvs3l7vMUx/e81sY3Z6HpXDVhWlUUot8vXU+qy/FZZRwc6VeMfa68t4Xe2mtn1vu/wNTyPiX/ANDl/wCU63o8j4l/9Dl/5TreuporfkXd/e/8zyfrT/kh/wCAQ/8AkTlvI+Jf/Q5f+U63o8j4l/8AQ5f+U63rqaKORd397/zD60/5If8AgEP/AJEytFk8cWOpw3WseI/7Ts03eZbfY4Yd+VIH7xMsMMQ3HXGO9ey15fXqFdNFWTR4uYS55RlZL0SX4JJH/9L70rg9a/5CU3/Af/QRXeVwetf8hKb/AID/AOgis6mx3YP436GXRRRXOesFFFFAHUeG/wDl4/4B/wCzUeJP+Xf/AIH/AOy0eG/+Xj/gH/s1HiT/AJd/+B/+y1t9g83/AJif67HL0UUViekFFFFAGpov/ISh/wCBf+gmuo1r/kGzf8B/9CFcvov/ACEof+Bf+gmuo1r/AJBs3/Af/QhW0fhZ5tf+PH5fmcHRRRWJ6QUUUUAFeoV5fXqFbU+p5uN+z8z/0/vSuD1r/kJTf8B/9BFd5XB61/yEpv8AgP8A6CKzqbHdg/jfoZdFFFc56wUUUUAdR4b/AOXj/gH/ALNR4k/5d/8Agf8A7LR4b/5eP+Af+zUeJP8Al3/4H/7LW32Dzf8AmJ/rscvRRRWJ6QUUUUAami/8hKH/AIF/6Ca6jWv+QbN/wH/0IVy+i/8AISh/4F/6Ca6jWv8AkGzf8B/9CFbR+Fnm1/48fl+ZwdFFFYnpBRRRQAV6hXl9eoVtT6nm437PzP/U+9KKKKACiiigAooooAKKKKACiiigAooooAKKKKACiiigAooooAKKKKAP/9k=";
export const MOCK_SCREENSHOT: Screenshot = { mimeType: "image/jpeg", width: 160, height: 90, size: 2560, base64: PAGE_JPEG };

/** A browser flow's validation: "Open shop" (a page load with a stylesheet, scripts, fonts
 * from another origin, images, a revalidated image (304), xhr and fetch, two images that finish after the
 * transaction, DOMContentLoaded and load), "Product gallery" with `requests` images, a
 * transaction that did not use the browser, and "Checkout", whose document fails. */
function browserEvents(options: StreamOptions): EngineEvent[] {
  const events: EngineEvent[] = [{ type: "phase", message: "Starting the browser…" }, { type: "flow", name: "Shop in a browser" }];
  const epoch = Date.now(), flowId = "flows/shop-browser.ts#shopBrowser", flowName = "Shop in a browser";
  let clock = 20, n = 0;
  const origin = "https://shop.example.com";
  const request = (tx: { id: string; name: string; start: number }, method: string, path: string, type: string, at: number, ms: number, extra: Partial<Sample> = {}): Sample => {
    const other = /^[a-z0-9.-]+\.[a-z]+\//.test(path);
    const url = other ? `https://${path}` : `${origin}${path}`;
    const status = extra.status ?? 200;
    // A revalidation the server answered 304: headers only on the wire, no body.
    const notModified = status === 304;
    n++;
    return {
      type: "sample", kind: "request", name: `${method} ${path.split("?")[0]}`, ok: status < 400, status, ms, startMs: at, startEpochMs: epoch + at, sent: 420, received: notModified ? 160 : 1200 + (n % 7) * 900,
      transaction: tx.name, transactionId: tx.id, transactionStartMs: tx.start, error: status >= 400 ? `status ${status}` : null, url, protocol: "HTTP/2", method, resourceType: type, flowId, flowName,
      requestHeaders: `${method} ${url}\naccept: */*\nuser-agent: Mozilla/5.0 HeadlessChrome/145.0\n${notModified ? 'if-none-match: "logo-7"\n' : ""}`,
      responseHeaders: notModified ? `HTTP/2 304\netag: "logo-7"\ncache-control: no-cache\n`
        : `HTTP/2 ${status}\ncontent-type: ${type === "document" ? "text/html" : type === "stylesheet" ? "text/css" : type === "script" ? "text/javascript" : type === "image" ? "image/jpeg" : type === "font" ? "font/woff2" : "application/json"}\ncache-control: max-age=3600\n`,
      responseBody: type === "document" ? "<!doctype html><html><head><title>Shop</title></head><body><h1>Products</h1></body></html>" : type === "xhr" || type === "fetch" ? '{"items":3}' : type === "font" ? "binary, 21480 bytes" : type === "image" ? null : "/* … */",
      responseImage: type === "image" && !notModified ? { mimeType: "image/jpeg", size: 2560, base64: PAGE_JPEG } : undefined,
      responseBodyUnavailable: notModified ? "none was sent: the server answered 304 Not Modified and the browser used its cached copy" : undefined,
      attemptedIp: "203.0.113.10",
      responseStats: { dnsMs: n === 1 ? 4.2 : null, connectionMs: n === 1 ? 6.1 : null, sslMs: n === 1 ? 9.3 : null, source: null, destination: "203.0.113.10:443", tlsVersion: "TLSv1_3", reused: n !== 1, ttfbMs: ms * 0.6, waitMs: ms * 0.6 - (n === 1 ? 19.6 : 0), gapMs: 0, receiveMs: ms * 0.4, totalMs: ms, overheadMs: 0, encodedBytes: notModified ? 0 : 1000, decodedBytes: notModified ? 0 : 2400, compression: notModified ? null : "br" },
      ...extra,
    };
  };
  const transaction = (tx: { id: string; name: string; start: number }, ms: number, extra: Partial<Sample> = {}): Sample => ({
    type: "sample", kind: "transaction", name: tx.name, ok: true, status: 0, ms, startMs: tx.start, startEpochMs: epoch + tx.start, sent: 0, received: 0, transaction: null, transactionId: tx.id, transactionStartMs: tx.start,
    error: null, url: null, requestHeaders: null, responseHeaders: null, responseBody: null, flowId, flowName, ...extra,
  });
  const mark = (tx: { id: string }, name: "domContentLoaded" | "load", at: number): EngineEvent => ({ type: "browserMark", transactionId: tx.id, name, startMs: at });
  // A line of the browser console, as the engine sends it in a validation.
  const say = (tx: { id: string; name: string }, level: "error" | "warning" | "info", source: string, text: string, at: number, url?: string, line?: number): EngineEvent =>
    ({ type: "browserConsole", level, source, text, url, line, startMs: at, transactionId: tx.id, transaction: tx.name, flowId, flowName });
  // A page metric as the engine sends it: a custom sample under the transaction, its value in
  // `pageMetric` (a score's `ms` is the score times 1000), `startMs` the navigation's start.
  const metric = (tx: { id: string; name: string }, name: string, value: number, navigation: number, extra: { url?: string; element?: string } = {}): Sample => {
    const unit = name === "CLS" ? "score" : "ms";
    return {
      type: "sample", kind: "custom", name: `${tx.name} › ${name}`, ok: true, status: 0, ms: unit === "score" ? value * 1000 : value, startMs: clock,
      sent: 0, received: 0, transaction: tx.name, transactionId: tx.id, error: null, url: null, requestHeaders: null, responseHeaders: null, responseBody: null,
      flowId, flowName, pageMetric: { metric: name, value, unit, url: extra.url ?? null, element: extra.element ?? null, navigationStartMs: unit === "ms" && name !== "INP" ? navigation : null },
    };
  };

  // What the transaction cost the browser, sent as it closes: the main thread's time and the
  // pages' state at its end (`browserStats`), and a long animation frame that blocked it (`browserLongFrame`).
  type PageState = { page: string; elements?: number; nodes: number; listeners: number; documents: number; frames: number; heapUsed: number; heapTotal: number };
  const pageStats = (tx: { id: string; name: string }, cpu: [number, number, number, number], counts: [number, number], pages: PageState[]): EngineEvent =>
    ({ type: "browserStats", transactionId: tx.id, transaction: tx.name, flowId, flowName, cpu: { taskMs: cpu[0], scriptMs: cpu[1], layoutMs: cpu[2], styleMs: cpu[3] }, layouts: counts[0], styleRecalcs: counts[1], pages });
  const longFrame = (tx: { id: string; name: string }, page: string, at: number, durationMs: number, blockingMs: number, scripts?: { invoker?: string; invokerType?: string; url?: string; function?: string; durationMs: number }[]): EngineEvent =>
    ({ type: "browserLongFrame", transactionId: tx.id, transaction: tx.name, flowId, flowName, page, startMs: at, durationMs, blockingMs, scripts });
  const MiB = 1048576;

  // An event stream's record: its response's headers, no body (its events follow it).
  const stream: Partial<Sample> = { responseHeaders: "HTTP/2 200\ncontent-type: text/event-stream\ncache-control: no-cache\n", responseBody: null, received: 160,
    responseBodyUnavailable: "an event stream: its body is its server-sent events, shown as they arrived" };
  const sse = (tx: { id: string }, requestId: string, eventName: string, eventId: string, data: string, at: number): EngineEvent =>
    ({ type: "serverSentEvent", requestId, eventName, eventId, data, size: data.length, startMs: at, transactionId: tx.id, flowId, flowName });

  // A WebSocket's handshake, and the messages and close that follow it, as the engine sends them.
  const socket: Partial<Sample> = { status: 101, responseBody: null, received: 0, responseHeaders: "HTTP/1.1 101 Switching Protocols\nupgrade: websocket\nconnection: Upgrade\n",
    responseBodyUnavailable: "a WebSocket: what it carried is shown as its messages" };
  const frame = (tx: { id: string }, requestId: string, direction: "sent" | "received", data: string, at: number, opcode = 1, extra: Record<string, unknown> = {}): EngineEvent =>
    ({ type: "webSocketFrame", requestId, direction, opcode, data, size: opcode === 2 ? Math.floor(data.length * 3 / 4) : new TextEncoder().encode(data).length, startMs: at, transactionId: tx.id, flowId, flowName, ...extra });
  const closed = (tx: { id: string }, requestId: string, at: number): EngineEvent => ({ type: "webSocketClosed", requestId, startMs: at, transactionId: tx.id, flowId, flowName });
  // A frame the page presented, with --filmstrip.
  const film = (tx: { id: string }, step: number, at: number): EngineEvent[] =>
    options.filmstrip ? [{ type: "filmstripFrame", page: "p1", ...shopFrame(step), startMs: at, transactionId: tx.id, flowId, flowName }] : [];

  // A page load, with what it embeds, and two images that are still loading as it ends.
  const shop = { id: "b-shop", name: "Open shop", start: clock };
  const s = shop.start;
  events.push(
    ...film(shop, 0, s - 12),
    request(shop, "GET", "/", "document", s, 48),
    ...film(shop, 1, s + 55),
    request(shop, "GET", "/assets/shop.css", "stylesheet", s + 50, 14),
    request(shop, "GET", "/assets/app.js?v=8f3e1c", "script", s + 51, 31),
    request(shop, "GET", "fonts.example.net/inter/inter-var-latin-ext-wght-normal.woff2", "font", s + 66, 22),
    request(shop, "GET", "/assets/logo.svg", "image", s + 52, 9, { status: 304, responseBody: null }),
    request(shop, "GET", "/img/hero.jpg", "image", s + 70, 38),
    mark(shop, "domContentLoaded", s + 84),
    say(shop, "info", "console", "app 8f3e1c started", s + 85, `${origin}/assets/app.js?v=8f3e1c`, 12),
    metric(shop, "DOMContentLoaded", 84, s),
    metric(shop, "FCP", 62, s),
    ...film(shop, 2, s + 62),
    request(shop, "GET", "/api/cart", "xhr", s + 86, 19),
    // Two event streams, an EventSource's and a fetch's: each record ends at its response,
    // and the events that come after are kept for "Save as HTTP flow".
    request(shop, "GET", "/api/live/prices", "eventsource", s + 88, 7, { ...stream, requestId: "p1:prices" }),
    request(shop, "GET", "/api/assistant/stream", "fetch", s + 89, 11, { ...stream, requestId: "p1:assistant" }),
    request(shop, "GET", "/ws/chat", "websocket", s + 90, 6, { ...socket, requestId: "p1:ws1", protocol: "WebSocket", url: "wss://shop.example.com/ws/chat" }),
    request(shop, "GET", "/ws/telemetry", "websocket", s + 91, 5, { ...socket, requestId: "p1:ws2", protocol: "WebSocket", url: "wss://shop.example.com/ws/telemetry" }),
    frame(shop, "p1:ws1", "sent", '{"type":"hello","user":"demo"}', s + 97),
    frame(shop, "p1:ws1", "received", '{"type":"welcome","session":"c1f0","motd":"Welcome back","features":["chat","presence","typing"],"limits":{"rate":20,"size":65536}}', s + 99),
    frame(shop, "p1:ws1", "received", "typing…", s + 108),
    frame(shop, "p1:ws1", "sent", "ping?", s + 112),
    frame(shop, "p1:ws1", "received", "AAEC/wCAgP8=", s + 118, 2),
    frame(shop, "p1:ws1", "received", '{"type":"history","items":[' + Array.from({ length: 60 }, (_, i) => `{"id":${i},"text":"message ${i}"}`).join(",") + "]}", s + 125, 1, { truncated: true, size: 70000 }),
    frame(shop, "p1:ws2", "received", '{"cpu":0.31}', s + 100),
    frame(shop, "p1:ws2", "received", "", s + 130, 1, { dropped: true, data: undefined, size: undefined }),
    closed(shop, "p1:ws1", s + 127),
    sse(shop, "p1:prices", "price", "1", '{"sku":"tee-42","eur":19.5}', s + 102),
    sse(shop, "p1:assistant", "message", "", '{"delta":"Hello"}', s + 104),
    metric(shop, "LCP", 96, s, { url: `${origin}/img/hero.jpg`, element: "img.hero" }),
    ...film(shop, 3, s + 96),
    ...film(shop, 4, s + 124),
    mark(shop, "load", s + 131),
    metric(shop, "Load", 131, s),
    // Its analytics beacon is ignored and two ad requests are blocked: counts, not rows.
    transaction(shop, 136, { screenshot: MOCK_SCREENSHOT, filtered: [{ pattern: "*.doubleclick.net", blocked: 2, ignored: 0 }, { pattern: "**/collect?*", blocked: 0, ignored: 1 }] }),
    pageStats(shop, [118, 61, 14, 9], [6, 11], [{ page: "/", elements: 1240, nodes: 2318, listeners: 164, documents: 2, frames: 2, heapUsed: 11.4 * MiB, heapTotal: 18 * MiB }]),
    longFrame(shop, "/", s + 74, 112, 62, [{ invoker: "Window.onload", invokerType: "event-listener", url: `${origin}/assets/app.js?v=8f3e1c`, function: "hydrate", durationMs: 71 }, { invoker: "SCRIPT", invokerType: "classic-script", url: `${origin}/assets/vendor.js`, durationMs: 18 }]),
    // A long frame can arrive after its transaction's stats.
    longFrame(shop, "/", s + 120, 64, 14, [{ invoker: "TimerHandler:setTimeout", invokerType: "user-callback", url: `${origin}/assets/app.js?v=8f3e1c`, durationMs: 39 }]),
    // Late: they finish after the transaction's event, and belong to it all the same.
    request(shop, "GET", "/img/lazy/product-teaser-1.jpg", "image", s + 128, 64),
    request(shop, "GET", "/img/lazy/product-teaser-2.jpg", "image", s + 129, 71),
  );
  clock = s + 200;

  // A click without a navigation: no page load, its INP.
  const cart = { id: "b-cart", name: "Add to cart", start: clock };
  // Its recommendations: a cross-origin fetch whose preflight passes and whose answer CORS
  // refuses; the console says why.
  const api = "https://api.example.net/v1/recommendations";
  events.push(
    request(cart, "POST", "/api/cart", "fetch", clock + 20, 26),
    ...film(cart, 5, clock + 47),
    request(cart, "OPTIONS", "api.example.net/v1/recommendations", "preflight", clock + 21, 12, { status: 204, responseBody: null }),
    request(cart, "GET", "api.example.net/v1/recommendations", "fetch", clock + 34, 15, {
      ok: false, status: 403, responseBody: null, responseBodyUnavailable: "the browser refused this response (see the error) and keeps no body of it",
      error: "net::ERR_FAILED · CORS: MissingAllowOriginHeader: the response has no Access-Control-Allow-Origin header",
      responseHeaders: "HTTP/2 403\ncontent-type: text/html\nserver: edge\n",
    }),
    say(cart, "error", "javascript", `Access to fetch at '${api}' from origin '${origin}' has been blocked by CORS policy: No 'Access-Control-Allow-Origin' header is present on the requested resource.`, clock + 49, `${origin}/`),
    say(cart, "error", "network", "Failed to load resource: net::ERR_FAILED", clock + 49.2, api),
    say(cart, "warning", "console", "recommendations unavailable TypeError: Failed to fetch", clock + 49.5, `${origin}/assets/app.js?v=8f3e1c`, 1042),
    metric(cart, "INP", 88, clock), transaction(cart, 52, { screenshot: MOCK_SCREENSHOT }),
    pageStats(cart, [47, 22, 6, 3], [2, 4], [{ page: "/", elements: 1262, nodes: 2351, listeners: 171, documents: 2, frames: 2, heapUsed: 12.1 * MiB, heapTotal: 18 * MiB }]),
  );
  clock += 60;

  // A page with many images: as long as the list must stay responsive with.
  const gallery = { id: "b-gallery", name: "Product gallery", start: clock };
  const many = Math.max(1, options.requests);
  // The shop's page load ends as the gallery's commits: its CLS is final.
  events.push(request(gallery, "GET", "/gallery?page=1&sort=popular", "document", clock, 40), metric(shop, "CLS", 0.042, s), metric(gallery, "FCP", 58, clock), ...film(gallery, 2, clock + 58), ...film(gallery, 6, clock + 90));
  for (let i = 0; i < many; i++) {
    const at = clock + 45 + i * 1.5;
    events.push(request(gallery, "GET", `${i % 5 === 4 ? "cdn.example.net" : ""}/img/products/${1000 + i}/thumbnail-400x400.jpg`, "image", at, 8 + (i * 7) % 30, i === 17 ? { status: 404 } : {}));
    if (i === 10) events.push(mark(gallery, "domContentLoaded", clock + 60), metric(gallery, "DOMContentLoaded", 60, clock));
  }
  const galleryEnd = 45 + many * 1.5 + 40;
  events.push(mark(gallery, "load", clock + galleryEnd - 2), metric(gallery, "Load", galleryEnd - 2, clock), transaction(gallery, galleryEnd, { screenshot: MOCK_SCREENSHOT }),
    metric(gallery, "LCP", 74, clock, { url: `${origin}/img/products/1000/thumbnail-400x400.jpg`, element: "img" }), metric(gallery, "CLS", 0, clock),
    // Two pages (the gallery opened a pop-up), the second without an element count.
    pageStats(gallery, [96, 38, 21, 12], [9, 16], [
      { page: "/gallery", elements: 3480 + many * 3, nodes: 7120 + many * 6, listeners: 412, documents: 3, frames: 3, heapUsed: 24.8 * MiB, heapTotal: 33 * MiB },
      { page: "/gallery/zoom", nodes: 640, listeners: 22, documents: 1, frames: 1, heapUsed: 780 * 1024, heapTotal: 2.5 * MiB },
    ]));
  clock += galleryEnd + 200;

  // No browser call: no screenshot.
  const think = { id: "b-think", name: "Think", start: clock };
  events.push(transaction(think, 1));
  clock += 5;

  // A failed main document: the transaction fails with it, and shows the page.
  const checkout = { id: "b-checkout", name: "Checkout", start: clock };
  events.push(
    request(checkout, "POST", "/checkout", "document", clock, 93, { status: 500, responseBody: "<h1>Internal error</h1>" }),
    transaction(checkout, 101, { ok: false, error: "POST /checkout: status 500", url: `${origin}/checkout`, screenshot: { ...MOCK_SCREENSHOT, size: 2744, base64: ERROR_JPEG } }),
  );
  clock += 110;
  // A transaction's bytes, as the engine sums them: those of its requests that finished before
  // it ended (the late ones, after its event, add nothing).
  const totals = new Map<string, { sent: number; received: number }>();
  for (const e of events) {
    if (e.type !== "sample" || !e.transactionId) continue;
    const total = totals.get(e.transactionId) ?? { sent: 0, received: 0 };
    if (e.kind === "request") { total.sent += e.sent; total.received += e.received; totals.set(e.transactionId, total); }
    else if (e.kind === "transaction") { e.sent = total.sent; e.received = total.received; totals.delete(e.transactionId); }
  }
  const counted = events.filter((e): e is Sample => e.type === "sample" && e.kind === "request");
  events.push({ type: "summary", seconds: clock / 1000, requests: counted.length, errors: counted.filter((e) => !e.ok).length, rows: [], startupMs: 2.1 });
  return events;
}

/** A played validation: what stops it, and what pauses and resumes it. */
export type Stream = { stop: () => void; pause: (paused: boolean) => void };

/** Plays the events over time: a request about every 8 ms (every 60 ms with think time).
 * Paused, it says so and where it holds (before the next transaction) and plays nothing
 * until it is resumed. */
export function streamValidation(emit: (event: EngineEvent) => void, exit: (code: number | null) => void, options: StreamOptions): Stream {
  const events = validationEvents(options);
  const failed = events.some((event) => event.type === "sample" && !event.ok);
  let next = 0, paused = false;
  const perTick = options.thinkTime ? 1 : 5;
  const timer = setInterval(() => {
    if (paused) return;
    for (let sent = 0; sent < perTick && next < events.length;) {
      const event = events[next++];
      emit(event);
      if (event.type === "sample" && event.kind === "request") sent++;
    }
    if (next >= events.length) { clearInterval(timer); exit(failed ? 1 : 0); }
  }, options.thinkTime ? 60 : 40);
  return {
    stop: () => clearInterval(timer),
    pause: (on) => {
      if (on === paused || next >= events.length) return;
      paused = on;
      emit({ type: on ? "paused" : "resumed" });
      if (!on) return;
      // The engine holds before the next transaction that has not started yet.
      const current = events.slice(0, next).reverse().find((e): e is Sample => e.type === "sample")?.transactionId;
      const ahead = events.slice(next).find((e): e is Sample => e.type === "sample" && e.transactionId != null && e.transactionId !== current);
      emit({ type: "held", at: "transaction", name: ahead?.transaction ?? ahead?.name ?? null, flowName: ahead?.flowName });
    },
  };
}
