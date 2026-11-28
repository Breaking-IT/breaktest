"use strict";
// Browser requests as request samples: one page's Chrome DevTools `Network.*` events, in the
// order they arrive, become finished request records. This is a pure function of the event
// sequence (no natives, no clock, no knowledge of transactions), so recorded sequences can be
// fed through it in a test (crates/bt-engine/tests/browser_capture.rs). `browser.js` decides
// what a record belongs to when it starts and what reaches the engine when it finishes.
//
// `feed(page, method, params, done)` takes one event and returns the record it started, if
// any; each record it finishes is pushed to `done`. A finished record has `sample` (what the
// engine records) and keeps what `details(record)` turns into headers and a request body for
// inspection. Only requests that went over the network are pushed. Never pushed: anything
// but http and https (`data:`, `blob:`), requests cancelled or blocked before a response, and
// responses Chromium served from its memory cache, disk cache or prefetch cache or that a
// service worker answered, without sending the request itself.
//
// A page can have a filter, the flow's `block` and `ignore` patterns compiled by the engine
// (bt-plan's url_pattern.rs) as `{pattern, regex}` lists. A request whose URL an `ignore`
// pattern matches, and no `block` pattern, is followed only as far as matching the raw
// headers of the request's other hops needs (`ignored`): its record never gets a sample,
// details or a body. A request a `block` pattern matches fails in the browser with
// `blockedReason: "inspector"` (bt blocked it); its record is pushed without a sample
// (`blocked`). Either way, when it is the page's main document and failed, it is pushed with
// a sample marked `unrecorded`: no request sample, but a failed page load.
//
// What went over the wire is what Chromium's `*ExtraInfo` events report: the raw request and
// response headers, sent only for an exchange with the network. A response served from a
// cache comes without them. A revalidation the server answers with 304 is an exchange:
// Chromium presents the cached response (often with status 200 and the cached headers), and
// `responseReceivedExtraInfo` carries the 304 and the headers that were sent; those win. An
// exchange's response may arrive before its raw headers: its record waits for them (a
// redirect hop's too: `redirectHasExtraInfo`), and they are matched to the request's
// responses in order.
globalThis.__btCapture = (() => {
    const page = (mainFrame, filter) => ({
        mainFrame, origin: "", requests: new Map(), early: new Map(),
        ignore: filter && filter.ignore && filter.ignore.length ? filter.ignore : undefined,
        block: filter && filter.block && filter.block.length ? filter.block : undefined,
        // Raw response headers not yet matched to a response, and records that ended and wait
        // for theirs, by request id, in order.
        extras: new Map(), waiting: new Map(),
    });
    const clear = p => { p.requests.clear(); p.early.clear(); p.extras.clear(); p.waiting.clear(); };
    const queue = (map, id) => { let q = map.get(id); if (!q) map.set(id, q = []); return q; };
    const URL_PARTS = /^(https?):\/\/(?:[^@/?#]*@)?([^/?#]*)([^?#]*)/i;
    // HTTP versions as protocol requests name them.
    const protocolOf = p => {
        if (!p) return "";
        const v = String(p).toLowerCase();
        if (v === "h2" || v === "spdy") return "HTTP/2";
        if (v.startsWith("h3") || v === "quic") return "HTTP/3";
        return v.toUpperCase();
    };
    // TLS versions as protocol requests name them (`TLSv1_3`); QUIC carries TLS 1.3.
    const tlsOf = security => {
        const p = security && security.protocol;
        if (!p) return undefined;
        if (p === "QUIC") return "TLSv1_3";
        const m = /^TLS (\d)\.(\d)$/.exec(p);
        return m ? `TLSv${m[1]}_${m[2]}` : p;
    };
    const headerBytes = headers => {
        let n = 0;
        if (headers) for (const k in headers) n += k.length + String(headers[k]).length + 4;
        return n;
    };
    // Bytes of a base64 text, without decoding it.
    const base64Bytes = s => Math.max(0, Math.floor(s.length * 3 / 4) - (s.endsWith("==") ? 2 : s.endsWith("=") ? 1 : 0));
    const postBytes = request => {
        if (typeof request.postData === "string") return request.postData.length;
        let n = 0;
        if (request.postDataEntries) for (const e of request.postDataEntries) if (e.bytes) n += base64Bytes(e.bytes);
        return n;
    };
    const encoding = headers => {
        for (const k in headers) if (k.toLowerCase() === "content-encoding") {
            const v = String(headers[k]).trim().toLowerCase();
            return v && v !== "identity" ? v : undefined;
        }
        return undefined;
    };
    // The first pattern of `list` that matches `url`.
    const matching = (list, url) => {
        for (const f of list) if (f.regex.test(url)) return f.pattern;
        return undefined;
    };
    const cacheOf = response => response.fromDiskCache ? "disk" : response.fromPrefetchCache ? "prefetch"
        : response.fromServiceWorker ? "serviceWorker" : undefined;

    function begin(p, e) {
        const request = e.request, url = request.url;
        const parts = URL_PARTS.exec(url);
        if (!parts) return undefined;
        const host = parts[2].toLowerCase(), origin = parts[1].toLowerCase() + "://" + host, path = parts[3] || "/";
        const type = e.type ? String(e.type).toLowerCase() : "other";
        const document = type === "document" && e.frameId === p.mainFrame;
        // The page's origin is its main document's, from when that document starts.
        if (document) p.origin = origin;
        // Ignored, unless a block pattern matches too: block wins.
        let ignored = p.ignore && matching(p.ignore, url);
        if (ignored !== undefined && p.block && matching(p.block, url) !== undefined) ignored = undefined;
        const query = url.length > parts[0].length && url[parts[0].length] === "?" ? url.slice(parts[0].length).split("#")[0] : "";
        const r = {
            id: e.requestId, url, method: request.method, type, document, ignored, blocked: undefined,
            name: request.method + " " + (origin === p.origin ? path : host + path),
            target: path + query, ts: e.timestamp, wall: e.wallTime, request, extra: undefined,
            response: undefined, responseExtra: undefined, awaiting: false, cache: undefined,
            decoded: 0, sample: undefined, start: undefined,
        };
        const extra = p.early.get(e.requestId);
        if (extra) { r.extra = extra; p.early.delete(e.requestId); }
        p.requests.set(e.requestId, r);
        return r;
    }

    // `response` answers `r`: its raw headers are the next unmatched ones of the request, or
    // are still to come when Chromium says they will (`expects`) and no cache served it.
    function respond(p, r, response, expects) {
        r.response = response;
        if (!r.cache) r.cache = cacheOf(response);
        const q = p.extras.get(r.id);
        if (q && q.length) r.responseExtra = q.shift();
        else r.awaiting = !!expects && !r.cache;
    }

    // A record ends: now, or when its raw response headers arrive.
    function end(p, r, endTs, received, error, done) {
        if (p.requests.get(r.id) === r) p.requests.delete(r.id);
        if (r.awaiting) queue(p.waiting, r.id).push({r, endTs, received, error});
        else finish(p, r, endTs, received, error, done);
    }

    // `endTs` is on Chromium's monotonic clock, in seconds, as its events give it.
    function finish(p, r, endTs, received, error, done) {
        if (p.requests.get(r.id) === r) p.requests.delete(r.id);
        // Served from a cache or by a service worker without an exchange with the network: no
        // sample. A cached response Chromium completed over the network (the missing part of a
        // range) has raw headers and is one.
        if (r.cache && !r.extra && !r.responseExtra) return;
        const resp = r.response, wire = r.responseExtra;
        if (r.ignored !== undefined) {
            // Nothing of it is recorded; a failed main document is still a failed page load.
            if (!r.document) return;
            const status = wire && wire.statusCode > 0 ? wire.statusCode : resp ? resp.status : 0;
            const failure = error || (status >= 400 ? "status " + status : undefined);
            if (failure === undefined) return;
            r.sample = unrecorded(r, status, failure);
            done.push(r);
            return;
        }
        const t = resp && resp.timing && resp.timing.requestTime > 0 ? resp.timing : undefined;
        // Milliseconds on Chromium's clock. The request starts when Chromium's network stack
        // takes it (`requestTime`); the time the page queued it before that is not part of it.
        const start = t ? t.requestTime * 1000 : r.ts * 1000;
        const elapsed = Math.max(0, endTs * 1000 - start);
        const span = (a, b) => (a >= 0 && b >= a ? b - a : undefined);
        let dns, connect, ssl, ttfb = elapsed, send = 0;
        if (t) {
            dns = span(t.dnsStart, t.dnsEnd);
            ssl = span(t.sslStart, t.sslEnd);
            const whole = span(t.connectStart, t.connectEnd);
            // Chromium's connect includes the TLS handshake; protocol requests keep them apart.
            if (whole !== undefined) connect = Math.max(0, whole - (ssl || 0));
            const head = t.receiveHeadersStart > 0 ? t.receiveHeadersStart : t.receiveHeadersEnd;
            if (head >= 0) ttfb = Math.min(head, elapsed);
            send = Math.min(t.sendStart >= 0 ? t.sendStart : 0, ttfb);
        }
        const setup = Math.min((dns || 0) + (connect || 0) + (ssl || 0), ttfb);
        // The status and headers that went over the wire, not those of the cached response
        // Chromium completed a 304 with.
        const status = wire && wire.statusCode > 0 ? wire.statusCode : resp ? resp.status : 0;
        const headers = wire && wire.headers || resp && resp.headers;
        // A 304 has no body on the wire: what Chromium reads into the page is the cached copy.
        const notModified = status === 304;
        const bytes = received > 0 ? received : 0;
        const headerLength = resp && resp.encodedDataLength > 0 ? resp.encodedDataLength : 0;
        r.sample = {
            name: r.name, url: r.url, method: r.method, resourceType: r.type, document: r.document,
            status, protocol: protocolOf(resp && resp.protocol), tlsVersion: tlsOf(resp && resp.securityDetails),
            remoteIp: resp && resp.remoteIPAddress, remotePort: resp && resp.remotePort,
            // Epoch milliseconds: Chromium's wall time when the request was sent, moved to its start.
            startEpochMs: r.wall * 1000 + (start - r.ts * 1000),
            elapsedMs: elapsed, ttfbMs: ttfb, dnsMs: dns, connectMs: connect, sslMs: ssl,
            gapMs: Math.max(0, send - setup), waitMs: Math.max(0, ttfb - Math.max(send, setup)),
            receiveMs: Math.max(0, elapsed - ttfb), reused: !!(resp && resp.connectionReused),
            // The request line, headers and body as HTTP/1.1 would send them: an estimate.
            sent: r.method.length + r.target.length + 12 + headerBytes(r.extra || r.request.headers) + 2 + postBytes(r.request),
            received: bytes, encodedBytes: notModified ? 0 : Math.max(0, bytes - headerLength),
            decodedBytes: notModified ? 0 : r.decoded,
            compression: headers && !notModified ? encoding(headers) : undefined,
            error: error || (status >= 400 ? "status " + status : undefined),
        };
        done.push(r);
    }
    // A main document that failed but is no request sample.
    const unrecorded = (r, status, error) => ({
        name: r.name, url: r.url, method: r.method, resourceType: r.type, document: true,
        status, error, unrecorded: true,
    });
    // The last hop of a request has ended: nothing more is matched to it.
    const forget = (p, id) => {
        if (p.requests.has(id) || (p.waiting.get(id) || []).length) return;
        p.extras.delete(id); p.waiting.delete(id); p.early.delete(id);
    };

    const handlers = {
        "Network.requestWillBeSent"(p, e, done) {
            const previous = p.requests.get(e.requestId);
            if (previous && e.redirectResponse) {
                // A redirect: the hop before ends here, with the redirect as its response.
                respond(p, previous, e.redirectResponse, e.redirectHasExtraInfo);
                end(p, previous, e.timestamp, e.redirectResponse.encodedDataLength, undefined, done);
            } else if (previous) p.requests.delete(e.requestId);
            return begin(p, e);
        },
        "Network.requestWillBeSentExtraInfo"(p, e) {
            // Raw headers (cookies included) arrive before or after their request; a redirect
            // has one per hop.
            const r = p.requests.get(e.requestId);
            if (r && !r.extra) r.extra = e.headers;
            else p.early.set(e.requestId, e.headers);
        },
        "Network.responseReceived"(p, e) {
            const r = p.requests.get(e.requestId);
            if (r) respond(p, r, e.response, e.hasExtraInfo);
        },
        "Network.responseReceivedExtraInfo"(p, e, done) {
            // The raw headers of the request's earliest response still without them: a hop
            // that ended, the response under way, or one still to come.
            const id = e.requestId, waiting = p.waiting.get(id);
            if (waiting && waiting.length) {
                const w = waiting.shift();
                w.r.responseExtra = e;
                w.r.awaiting = false;
                finish(p, w.r, w.endTs, w.received, w.error, done);
                forget(p, id);
                return;
            }
            const r = p.requests.get(id);
            if (r && r.awaiting) { r.responseExtra = e; r.awaiting = false; }
            else queue(p.extras, id).push(e);
        },
        "Network.requestServedFromCache"(p, e) {
            const r = p.requests.get(e.requestId);
            if (r) r.cache = "memory";
        },
        "Network.dataReceived"(p, e) {
            const r = p.requests.get(e.requestId);
            if (r && e.dataLength > 0 && r.ignored === undefined) r.decoded += e.dataLength;
        },
        "Network.loadingFinished"(p, e, done) {
            const r = p.requests.get(e.requestId);
            if (!r) return;
            end(p, r, e.timestamp, e.encodedDataLength, undefined, done);
            forget(p, e.requestId);
        },
        "Network.loadingFailed"(p, e, done) {
            const r = p.requests.get(e.requestId);
            if (!r) return;
            const cancelled = e.canceled || !!e.blockedReason
                || e.errorText === "net::ERR_ABORTED" || e.errorText === "net::ERR_BLOCKED_BY_CLIENT";
            // A failure ends the record now: raw headers that might still come do not delay it.
            r.awaiting = false;
            // Blocked by bt (DevTools blocks it, as `Network.setBlockedURLs` and
            // `Fetch.failRequest` do): no sample; a main document is a failed page load.
            const blocked = e.blockedReason === "inspector" && p.block ? matching(p.block, r.url) : undefined;
            if (blocked !== undefined) {
                p.requests.delete(r.id);
                r.blocked = blocked;
                r.ignored = undefined;
                if (r.document) r.sample = unrecorded(r, 0, "blocked by the browser.block pattern `" + blocked + "`");
                done.push(r);
                forget(p, e.requestId);
                return;
            }
            if (!r.response) {
                // Cancelled or blocked before a response: not a sample. Any other failure is.
                if (cancelled) p.requests.delete(r.id);
                else finish(p, r, e.timestamp, 0, e.errorText || "request failed", done);
            } else {
                // Cut off after its response: recorded with that response, ending here.
                finish(p, r, e.timestamp, r.response.encodedDataLength, cancelled ? undefined : e.errorText || "request failed", done);
            }
            forget(p, e.requestId);
        },
    };
    const EVENTS = Object.freeze(Object.keys(handlers));
    function feed(p, method, params, done) {
        const handler = handlers[method];
        return handler && params ? handler(p, params, done) : undefined;
    }

    const lines = headers => {
        let out = "";
        if (headers) for (const k in headers) out += k + ": " + headers[k] + "\n";
        return out;
    };
    // The exchange as text, for inspection: the headers that went over the wire when Chromium
    // reported them (cookies included), else the ones the page set; the request body as the
    // page sent it (text), or as base64 when Chromium gives it only as bytes.
    function details(r) {
        const resp = r.response, wire = r.responseExtra, protocol = r.sample.protocol || "HTTP/1.1";
        const status = r.sample.status;
        const request = `${r.method} ${r.url}\n` + lines(r.extra || r.request.headers);
        // The reason phrase as it was sent (HTTP/1.1), else the one of the status shown.
        const sentLine = wire && typeof wire.headersText === "string" ? /^HTTP\/[\d.]+ \d{3} ?([^\r\n]*)/.exec(wire.headersText) : null;
        const reason = sentLine ? sentLine[1] : resp && status === resp.status ? resp.statusText : status === 304 ? "Not Modified" : "";
        const response = resp
            ? `${protocol} ${status}${reason ? " " + reason : ""}\n` + lines((wire && wire.headers) || resp.headers)
            : "";
        let body = typeof r.request.postData === "string" ? r.request.postData : undefined, bodyBase64;
        if (body === undefined && r.request.postDataEntries) {
            const parts = r.request.postDataEntries.filter(e => e.bytes).map(e => e.bytes);
            if (parts.length === 1) bodyBase64 = parts[0];
        }
        const contentType = status !== 304 && resp && resp.mimeType || "";
        return {request, response, body, bodyBase64, bodySize: postBytes(r.request), contentType};
    }
    return Object.freeze({page, clear, feed, details, matching, EVENTS});
})();
