// A validation that takes its time, for the browser preview: transactions of a few requests
// that arrive one after the other, some of them failing, so the validation window can be
// worked on without the engine (`?stream=<requests>`, and with `?large=<requests>`).

import type { EngineEvent, Sample } from "./backend.ts";

export type StreamOptions = { requests: number; stopOnError: boolean; thinkTime: boolean };

/** The events of a validation of about `requests` requests, in order. Every seventh
 * transaction has a failing request; with `stopOnError` the first failure ends the list. */
export function validationEvents(options: StreamOptions): EngineEvent[] {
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
  const done = () => made >= options.requests || (options.stopOnError && errors > 0);
  for (let flow = 0; !done(); flow++) {
    events.push({ type: "flow", name: flows[flow % flows.length] });
    // Each flow: a share of the requests in transactions, then two requests outside any.
    const share = Math.ceil(options.requests / flows.length);
    const until = Math.min(options.requests, made + share);
    while (made < until - 2 && !done()) {
      transaction++;
      const group = { id: `tx-${transaction}`, name: `Step ${transaction}`, start: clock };
      const size = Math.min(2 + (transaction % 4), until - 2 - made);
      let ok = true;
      for (let i = 0; i < size; i++) {
        const name = `Request ${made + 1}`;
        const passes = !(transaction % 7 === 0 && i === 1);
        events.push({ type: "requestStart", name });
        events.push(request(name, passes, group));
        if (!passes) { ok = false; errors++; if (options.stopOnError) break; }
      }
      events.push({ type: "sample", kind: "transaction", name: group.name, ok, status: 0, ms: clock - group.start, startMs: group.start, startEpochMs: epoch + group.start, sent: 0, received: 0, transaction: null, transactionId: group.id, error: ok ? null : "a request failed", url: null, requestHeaders: null, responseHeaders: null, responseBody: null });
    }
    for (let i = 0; i < 2 && !done(); i++) {
      const name = `Request ${made + 1}`;
      events.push({ type: "requestStart", name });
      events.push(request(name, true, null));
    }
  }
  events.push({ type: "summary", seconds: clock / 1000, requests: made, errors, rows: [], startupMs: 2.1 });
  return events;
}

/** Plays the events over time: a request about every 8 ms (every 60 ms with think time).
 * Returns what stops it. */
export function streamValidation(emit: (event: EngineEvent) => void, exit: (code: number | null) => void, options: StreamOptions): () => void {
  const events = validationEvents(options);
  const failed = events.some((event) => event.type === "sample" && !event.ok);
  let next = 0;
  const perTick = options.thinkTime ? 1 : 5;
  const timer = setInterval(() => {
    for (let sent = 0; sent < perTick && next < events.length;) {
      const event = events[next++];
      emit(event);
      if (event.type === "sample" && event.kind === "request") sent++;
    }
    if (next >= events.length) { clearInterval(timer); exit(failed ? 1 : 0); }
  }, options.thinkTime ? 60 : 40);
  return () => clearInterval(timer);
}
