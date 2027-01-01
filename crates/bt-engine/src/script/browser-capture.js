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
// inspection. Only requests that went over the network are pushed: http and https requests,
// and the handshakes of WebSockets (`resourceType: "websocket"`, from `Network.webSocket*`,
// ended by the handshake's response; their frames are `browser.js`'s). Event streams (a
// response of type `text/event-stream`, to an EventSource or to a fetch or XHR that reads one)
// stay open for as long as the page wants, so their record ends at their response too, as a
// stream (`stream`): it is pushed with that response's status and headers, and the end of its
// request, when the stream ends or the page closes, is neither a second record nor a failure.
// `stream(page, requestId)` gives such a record while its request runs; its events are
// `browser.js`'s (`eventStream` reads them from the body of a fetch). Never pushed: anything
// else (`data:`, `blob:`), requests cancelled (except a timed-out navigation), aborted or blocked by DevTools
// before a response, and responses Chromium served from its memory cache, disk cache or
// prefetch cache or that a service worker answered, without sending the request itself. A
// failed request's `error` says why (`failure`): a CORS refusal, a policy that blocked it, no
// connection; one whose response arrived and was refused keeps that response's status and
// headers. One the page cancelled after its response (aborted, or left behind by a
// navigation: ended when the next main document's response comes) is pushed with that response
// and the body bytes that came, marked `aborted`: no failure, but its body may be incomplete.
//
// A page can have a filter, the flow's `block` and `ignore` patterns compiled by the engine
// (bt-plan's url_pattern.rs) as `{pattern, regex}` lists. A request whose URL an `ignore`
// pattern matches, and no `block` pattern, is followed only as far as matching the raw
// headers of the request's other hops needs (`ignored`): its record never gets a sample,
// details or a body. A request a `block` pattern matches fails in the browser with
// `blockedReason: "inspector"` (bt blocked it); its record is pushed without a sample
// (`blocked`). Neither is a failure: what the flow does with the page decides that.
//
// What went over the wire is what Chromium's `*ExtraInfo` events report: the raw request and
// response headers, sent only for an exchange with the network. A response served from a
// cache comes without them. A revalidation the server answers with 304 is an exchange:
// Chromium presents the cached response (often with status 200 and the cached headers), and
// `responseReceivedExtraInfo` carries the 304 and the headers that were sent; those win. An
// exchange's response may arrive before its raw headers: its record waits for them (a
// redirect hop's too: `redirectHasExtraInfo`), and they are matched to the request's
// responses in order.
//
// `links(page, record)` says, for a validation, which request a record is: `requestId`,
// unique per hop (the page's `prefix`, then Chromium's id for the first hop and `<id>:<n>` for
// the nth hop after it), `redirectedFrom` (the hop before, on a hop that followed a redirect)
// and `initiator`: the request a CORS preflight is for (`preflight`), the document or
// stylesheet that referenced it (`parser`), the script at the top of the stack that sent it
// (`script`); and `cookies`, those Chromium sent with it (`requestWillBeSentExtraInfo`).
globalThis.__btCapture = (() => {
    const page = (mainFrame, filter, prefix = "", inspect = true) => ({
        mainFrame, origin: "", prefix, inspect, requests: new Map(), early: new Map(),
        // Chromium's wall clock minus its monotonic one, from the latest event that has both.
        offset: undefined,
        ignore: filter && filter.ignore && filter.ignore.length ? filter.ignore : undefined,
        block: filter && filter.block && filter.block.length ? filter.block : undefined,
        // Raw response headers not yet matched to a response, and records that ended and wait
        // for theirs, by request id, in order.
        extras: new Map(), waiting: new Map(),
        // CORS preflights, by the id of the request they were sent for.
        preflights: new Map(),
        // Event streams whose record ended at their response, while their request runs.
        streams: new Map(),
    });
    const clear = p => { p.document = undefined; p.requests.clear(); p.early.clear(); p.extras.clear(); p.waiting.clear(); p.preflights.clear(); p.streams.clear(); };
    const queue = (map, id) => { let q = map.get(id); if (!q) map.set(id, q = []); return q; };
    const URL_PARTS = /^(https?|wss?):\/\/(?:[^@/?#]*@)?([^/?#]*)([^?#]*)/i;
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
    const postBytes = ({request, extra}) => {
        // CDP can omit large bodies and file parts. Use the wire length when
        // available, including for text where JS string length counts UTF-16 units.
        if (request.hasPostData) {
            const size = contentLength(extra || request.headers);
            if (Number.isSafeInteger(size)) return size;
        }
        if (typeof request.postData === "string") return request.postData.length;
        let n = 0;
        if (request.postDataEntries) for (const e of request.postDataEntries) if (e.bytes) n += base64Bytes(e.bytes);
        return n;
    };
    // The header's value as a byte count, or undefined.
    const contentLength = headers => {
        for (const k in headers) if (k.toLowerCase() === "content-length") {
            const v = String(headers[k]).trim();
            return /^\d+$/.test(v) ? Number(v) : undefined;
        }
        return undefined;
    };
    // The body's bytes on the wire: all received but what Chromium had at the response, its
    // headers. With the page's requests open to interception (`Fetch.enable`, which `block`
    // patterns turn on) Chromium counts an HTTP/2 or HTTP/3 body into what it had at the
    // response, so what is left is a few bytes or none. Then the body's size is its
    // Content-Length, or the decoded size of one that was not compressed; else it is unknown
    // (null). HTTP/1.1 is counted as it should be either way.
    const bodyOnWire = (p, r, resp, headers, bytes, compression, error) => {
        if (r.method === "HEAD") return 0;
        const multiplexed = !!(resp && resp.protocol) && !/^http\/1/i.test(resp.protocol);
        if (!(p.block && multiplexed)) {
            const headerLength = resp && resp.encodedDataLength > 0 ? resp.encodedDataLength : 0;
            return Math.max(0, bytes - headerLength);
        }
        const length = error === undefined && headers ? contentLength(headers) : undefined;
        if (length !== undefined) return length;
        return compression === undefined ? r.decoded : null;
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
    // A response whose body is an event stream.
    const EVENT_STREAM = /^\s*text\/event-stream\s*(;|$)/i;
    const eventStreaming = response => {
        if (EVENT_STREAM.test(response.mimeType || "")) return true;
        const headers = response.headers;
        if (headers) for (const k in headers) if (k.toLowerCase() === "content-type") return EVENT_STREAM.test(String(headers[k]));
        return false;
    };
    const cacheOf = response => response.fromDiskCache ? "disk" : response.fromPrefetchCache ? "prefetch"
        : response.fromServiceWorker ? "serviceWorker" : undefined;

    // `previous`: the request's hop before this one.
    function begin(p, e, previous) {
        const request = e.request, url = request.url;
        const parts = URL_PARTS.exec(url);
        if (!parts) return undefined;
        // A WebSocket's origin is that of the http(s) URL it upgrades.
        const scheme = parts[1].toLowerCase().replace(/^ws/, "http");
        const host = parts[2].toLowerCase(), origin = scheme + "://" + host, path = parts[3] || "/";
        const type = e.type ? String(e.type).toLowerCase() : "other";
        const document = type === "document" && e.frameId === p.mainFrame;
        // The page's origin is its main document's, from when that document starts.
        if (document) p.origin = origin;
        // Ignored, unless a block pattern matches too: block wins.
        let ignored = p.ignore && matching(p.ignore, url);
        if (ignored !== undefined && p.block && matching(p.block, url) !== undefined) ignored = undefined;
        const query = url.length > parts[0].length && url[parts[0].length] === "?" ? url.slice(parts[0].length).split("#")[0] : "";
        // Only a validation displays cookie details and script stacks. Error
        // samples can still need to know whether a request was a preflight.
        const initiator = e.initiator;
        const r = {
            id: e.requestId, url, method: request.method, type, document, ignored, blocked: undefined,
            name: request.method + " " + (origin === p.origin ? path : host + path),
            target: path + query, ts: e.timestamp, wall: e.wallTime, request, extra: undefined,
            response: undefined, responseExtra: undefined, awaiting: false, cache: undefined,
            decoded: 0, wire: 0, aborted: false, sample: undefined, start: undefined, stream: false,
            hop: previous ? previous.hop + 1 : 0, redirected: !!(previous && e.redirectResponse),
            initiator: p.inspect || initiator?.type === "preflight" ? initiator : undefined,
            serves: undefined, cookies: undefined, loader: e.loaderId,
            // When its first hop was sent, and (a main document) when its response came, on
            // Chromium's wall clock in seconds: whether a call waited for this navigation.
            began: previous ? previous.began : e.wallTime, answered: undefined,
            // A timed-out navigation already has its sample: the rest of it is only followed.
            reported: false,
        };
        const extra = p.early.get(e.requestId);
        if (extra) { r.extra = extra.headers; r.cookies = extra.associatedCookies; p.early.delete(e.requestId); }
        // A CORS preflight starts before the request it is sent for, under an id of its own.
        if (initiator && initiator.type === "preflight" && initiator.requestId) {
            // The request may fail long after its preflight. Keep only the result
            // needed to explain that failure, never the preflight's flow scope.
            r.preflight = {};
            p.preflights.set(initiator.requestId, r.preflight);
            // The hop it is for: the one under way without a response, else the next to start.
            const served = p.requests.get(initiator.requestId);
            r.serves = served ? (served.response ? served.hop + 1 : served.hop) : 0;
        }
        p.requests.set(e.requestId, r);
        if (document) p.document = r;
        return r;
    }

    // ---- why a request failed, in a line that stays the same for every request it hits ----
    // Chromium's `net::ERR_…` code, then what explains it: the CORS check that refused the
    // response (`corsErrorStatus`, Chromium's own console message says the same at length), what
    // blocked it (`blockedReason`), or the host and port no connection was made to. Nothing of
    // the URL's path or query: run results group errors by their text.
    const CORS = {
        DisallowedByMode: "the request's mode does not allow cross-origin requests",
        InvalidResponse: "the response is not valid for a CORS request",
        WildcardOriginNotAllowed: "Access-Control-Allow-Origin is * on a request with credentials",
        MissingAllowOriginHeader: "the response has no Access-Control-Allow-Origin header",
        MultipleAllowOriginValues: "Access-Control-Allow-Origin has more than one value",
        InvalidAllowOriginValue: "Access-Control-Allow-Origin is not a valid origin",
        AllowOriginMismatch: "Access-Control-Allow-Origin names another origin than the page's",
        InvalidAllowCredentials: "Access-Control-Allow-Credentials is not true on a request with credentials",
        CorsDisabledScheme: "the URL's scheme does not support CORS",
        PreflightInvalidStatus: "the preflight's status is not 2xx",
        PreflightDisallowedRedirect: "the preflight was redirected",
        PreflightWildcardOriginNotAllowed: "the preflight's Access-Control-Allow-Origin is * on a request with credentials",
        PreflightMissingAllowOriginHeader: "the preflight response has no Access-Control-Allow-Origin header",
        PreflightMultipleAllowOriginValues: "the preflight's Access-Control-Allow-Origin has more than one value",
        PreflightInvalidAllowOriginValue: "the preflight's Access-Control-Allow-Origin is not a valid origin",
        PreflightAllowOriginMismatch: "the preflight's Access-Control-Allow-Origin names another origin than the page's",
        PreflightInvalidAllowCredentials: "the preflight's Access-Control-Allow-Credentials is not true on a request with credentials",
        InvalidAllowMethodsPreflightResponse: "the preflight's Access-Control-Allow-Methods is not valid",
        InvalidAllowHeadersPreflightResponse: "the preflight's Access-Control-Allow-Headers is not valid",
        MethodDisallowedByPreflightResponse: "the preflight does not allow this method (Access-Control-Allow-Methods)",
        HeaderDisallowedByPreflightResponse: "the preflight does not allow this request header (Access-Control-Allow-Headers)",
        RedirectContainsCredentials: "a redirect's URL contains credentials",
        InsecurePrivateNetwork: "a public page may not request a private network address over plain HTTP",
        UnexpectedPrivateNetworkAccess: "the request reached a private network address it did not expect",
        LocalNetworkAccessPermissionDenied: "the page may not reach the local network; grant it with context permissions ['local-network-access']",
    };
    const BLOCKED = {
        csp: "the page's Content-Security-Policy", "mixed-content": "an http request from an https page",
        origin: "the origin", integrity: "its integrity check (SRI) failed", "content-type": "its content type",
        "subresource-filter": "Chromium's subresource filter",
        "corp-not-same-origin": "its Cross-Origin-Resource-Policy (same-origin)",
        "corp-not-same-site": "its Cross-Origin-Resource-Policy (same-site)",
        "coep-frame-resource-needs-coep-header": "the page's Cross-Origin-Embedder-Policy",
    };
    // Codes of a request that got no connection.
    const UNCONNECTED = /^net::ERR_(CONNECTION_REFUSED|CONNECTION_FAILED|CONNECTION_TIMED_OUT|ADDRESS_UNREACHABLE|ADDRESS_INVALID|INTERNET_DISCONNECTED|UNSAFE_PORT|NETWORK_ACCESS_DENIED|SOCKS_CONNECTION_FAILED|PROXY_CONNECTION_FAILED)$/;
    const PORTS = {http: "80", https: "443", ws: "80", wss: "443"};
    // `host:port` of a URL, and whether the host is an IPv4 or IPv6 address.
    const destination = url => {
        const parts = URL_PARTS.exec(url);
        if (!parts) return "";
        const authority = parts[2].toLowerCase(), v6 = authority.startsWith("[");
        const port = /:(\d+)$/.test(authority) && (!v6 || authority.includes("]:")) ? "" : ":" + PORTS[parts[1].toLowerCase()];
        const host = v6 ? authority.slice(0, authority.indexOf("]") + 1) : authority.replace(/:\d+$/, "");
        const family = v6 ? " (IPv6)" : /^\d+\.\d+\.\d+\.\d+$/.test(host) ? " (IPv4)" : "";
        return authority + port + family;
    };
    const failure = (p, r, e) => {
        const code = e.errorText || "request failed";
        let text = code;
        const cors = e.corsErrorStatus;
        if (cors && cors.corsError) {
            const param = cors.failedParameter ? ` (${String(cors.failedParameter).slice(0, 100)})` : "";
            const why = CORS[cors.corsError];
            text += ` · CORS: ${cors.corsError}${param}${why ? ": " + why : ""}`;
        } else if (e.blockedReason) {
            const by = BLOCKED[e.blockedReason];
            text += ` · blocked: ${e.blockedReason}${by ? ", by " + by : ""}`;
        } else if (UNCONNECTED.test(code)) {
            text += " · no connection to " + destination(r.url);
        } else if (code === "net::ERR_NAME_NOT_RESOLVED") {
            const parts = URL_PARTS.exec(r.url);
            if (parts) text += ` · ${parts[2].replace(/:\d+$/, "")} did not resolve`;
        }
        // The preflight sent for it, when it has ended: what it got.
        const pre = p.preflights.get(r.id);
        if (pre?.message) text += pre.message;
        return text;
    };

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

    function allowsError(record, value) {
        return record.allowedErrors?.some(rule =>
            (rule.method === undefined || rule.method === record.method) &&
            (rule.value === undefined || rule.value === value));
    }

    // `endTs` is on Chromium's monotonic clock, in seconds, as its events give it.
    function finish(p, r, endTs, received, error, done) {
        if (p.document === r) p.document = undefined;
        if (p.requests.get(r.id) === r) p.requests.delete(r.id);
        if (r.reported) return;
        // Served from a cache or by a service worker without an exchange with the network: no
        // sample. A cached response Chromium completed over the network (the missing part of a
        // range) has raw headers and is one.
        if (r.cache && !r.extra && !r.responseExtra) return;
        const resp = r.response, wire = r.responseExtra;
        // Nothing of an ignored request is recorded.
        if (r.ignored !== undefined) return;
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
        const compression = headers && !notModified ? encoding(headers) : undefined;
        let bytes = received > 0 ? received : 0;
        // An aborted HTTP/1 response may deliver decoded data before Chromium flushes its
        // encoded counter. Identity-encoded network bytes already delivered are a lower bound.
        if ((r.aborted || error) && !r.cache && !notModified && !compression && headers
            && resp && /^http\/1/i.test(resp.protocol) && r.method !== "HEAD" && r.decoded > r.wire) {
            bytes = Math.max(bytes, Math.max(0, resp.encodedDataLength || 0) + r.decoded);
        }
        const networkFailure = error && !allowsError(r, r.networkError) ? error : undefined;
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
            sent: r.method.length + r.target.length + 12 + headerBytes(r.extra || r.request.headers) + 2 + postBytes(r),
            received: bytes, encodedBytes: notModified ? 0 : bodyOnWire(p, r, resp, headers, bytes, compression, error),
            decodedBytes: notModified ? 0 : r.decoded,
            compression,
            aborted: r.aborted || undefined,
            error: networkFailure || (status >= 400 && !allowsError(r, status) ? "status " + status : undefined),
        };
        if (r.preflight) r.preflight.message = r.sample.error && !status
            ? ` · its preflight failed: ${r.sample.error.split(" · ")[0]}` : ` · preflight ${r.method} ${status}`;
        done.push(r);
    }
    // A WebSocket's handshake ends: answered (`101` or another status, which fails it) or with
    // `error`. One that failed before its request was sent starts and ends at `endTs`, on the
    // wall clock of the page's other requests.
    function socketEnd(p, r, endTs, error, done) {
        p.requests.delete(r.id);
        p.early.delete(r.id);
        if (!(r.ts > 0)) { r.ts = endTs; r.wall = endTs + (p.offset || 0); }
        const resp = r.response;
        const status = resp && resp.status > 0 ? resp.status : 0;
        const received = resp ? (typeof resp.headersText === "string" ? resp.headersText.length : headerBytes(resp.headers) + 20) : 0;
        if (!error && status !== 101) error = "status " + status;
        finish(p, r, endTs, received, error, done);
        // Headers only: frames are no part of it.
        if (r.sample) r.sample.encodedBytes = 0;
    }
    // The request of an event stream ends: its record ended at its response.
    const streamEnds = (p, id, done) => {
        const r = p.streams.get(id);
        if (!r) return false;
        p.streams.delete(id);
        // Still waiting for its raw response headers: it ends without them.
        const q = p.waiting.get(id), at = q ? q.findIndex(w => w.r === r) : -1;
        if (at >= 0) {
            const [w] = q.splice(at, 1);
            r.awaiting = false;
            finish(p, r, w.endTs, w.received, w.error, done);
        }
        forget(p, id);
        return true;
    };
    // A main document's response replaces the page's document: the requests of the documents
    // before it that have their response and are still open end here, cut off by the page
    // (`aborted`), as `loadingFailed` with `net::ERR_ABORTED` would end them. Chromium 145 sent
    // that itself right after the new document's response; Chromium 159 sends nothing for a
    // response whose body the page never read, so it would stay open for good. A response that
    // replaces nothing (204, 205, a download) leaves them be.
    const leftBehind = (p, doc, e, done) => {
        const resp = e.response;
        if (!e.loaderId || !resp || resp.status === 204 || resp.status === 205) return;
        for (const k in resp.headers || {}) {
            if (k.toLowerCase() === "content-disposition" && /^\s*attachment/i.test(String(resp.headers[k]))) return;
        }
        for (const r of [...p.requests.values()]) {
            if (r === doc || !r.response || !r.loader || r.loader === e.loaderId || r.type === "websocket") continue;
            r.aborted = true;
            r.awaiting = false;
            const atResponse = r.response.encodedDataLength > 0 ? r.response.encodedDataLength : 0;
            finish(p, r, e.timestamp, atResponse + r.wire, undefined, done);
            forget(p, r.id);
        }
    };
    // The last hop of a request has ended: nothing more is matched to it.
    const forget = (p, id) => {
        if (p.requests.has(id) || (p.waiting.get(id) || []).length) return;
        p.extras.delete(id); p.waiting.delete(id); p.early.delete(id); p.preflights.delete(id);
    };

    // The main document a timed-out call waited for, if any: a navigation that began at or
    // after `since` (epoch milliseconds, when the call was made) or, for a call that waits for
    // one already under way (`waits`), one without a response by then, or with one too when
    // the call waits for the document it is on to load (`loads`). One cancelled before the
    // call is none of its business.
    function awaited(p, since, waits, loads) {
        const r = p.document;
        if (!r || r.reported) return undefined;
        const wallMs = ts => (r.wall + ts - r.ts) * 1000;
        if (r.cancelledAt !== undefined && wallMs(r.cancelledAt) < since) return undefined;
        if (r.began * 1000 >= since) return r;
        if (!waits) return undefined;
        return loads || r.answered === undefined || wallMs(r.answered) >= since ? r : undefined;
    }

    // Playwright may time out before Chromium reports an end, or just after
    // Chromium cancelled the navigation. Only recover the last main-frame hop.
    // Chromium may go on with the request: what is reported is a copy, and the record stays
    // (`reported`) to take the raw headers, redirects and page change still to come.
    function timeout(p, r, now, reason, done) {
        if (!r || r !== p.document || r.reported || r.blocked !== undefined) return;
        // A completed hop waiting only for its raw headers is already accounted for.
        if (p.requests.get(r.id) !== r && r.cancelledAt === undefined) return;
        const end = r.cancelledAt ?? r.ts + Math.max(0, now / 1000 - r.wall);
        const copy = {...r, networkError: "net::ERR_TIMED_OUT", timedOut: true};
        copy.responseExtra ||= p.extras.get(r.id)?.[0];
        r.reported = true;
        p.document = undefined;
        finish(p, copy, end, (r.response?.encodedDataLength || 0) + r.wire, reason, done);
    }

    const handlers = {
        "Network.requestWillBeSent"(p, e, done) {
            const previous = p.requests.get(e.requestId);
            if (e.wallTime > 0) p.offset = e.wallTime - e.timestamp;
            if (previous && e.redirectResponse) {
                // A redirect: the hop before ends here, with the redirect as its response.
                respond(p, previous, e.redirectResponse, e.redirectHasExtraInfo);
                end(p, previous, e.timestamp, e.redirectResponse.encodedDataLength, undefined, done);
            } else if (previous) p.requests.delete(e.requestId);
            return begin(p, e, previous);
        },
        "Network.requestWillBeSentExtraInfo"(p, e) {
            // A fast response can finish before either raw header event arrives.
            // Match waiting hops first, even if a redirect has already reused the id.
            const waiting = p.waiting.get(e.requestId);
            const r = waiting?.find(w => !w.r.extra)?.r || p.requests.get(e.requestId);
            const associatedCookies = p.inspect ? e.associatedCookies : undefined;
            if (r && !r.extra) { r.extra = e.headers; r.cookies = associatedCookies; }
            else p.early.set(e.requestId, {headers: e.headers, associatedCookies});
        },
        // A WebSocket: its handshake is the record, from its creation (what it belongs to) to
        // the handshake's response, or to the error or close that came instead.
        "Network.webSocketCreated"(p, e) {
            if (p.requests.has(e.requestId)) return undefined;
            return begin(p, {requestId: e.requestId, type: "WebSocket", initiator: e.initiator,
                request: {url: e.url, method: "GET", headers: {}}}, undefined);
        },
        "Network.webSocketWillSendHandshakeRequest"(p, e) {
            const r = p.requests.get(e.requestId);
            if (!r || r.type !== "websocket") return;
            r.ts = e.timestamp;
            r.wall = e.wallTime;
            if (e.wallTime > 0) p.offset = e.wallTime - e.timestamp;
            if (e.request && e.request.headers) r.request.headers = e.request.headers;
        },
        "Network.webSocketHandshakeResponseReceived"(p, e, done) {
            const r = p.requests.get(e.requestId);
            if (!r || r.type !== "websocket") return;
            r.response = e.response || {};
            socketEnd(p, r, e.timestamp, undefined, done);
        },
        "Network.webSocketFrameError"(p, e, done) {
            const r = p.requests.get(e.requestId);
            if (r && r.type === "websocket") socketEnd(p, r, e.timestamp, e.errorMessage || "WebSocket error", done);
        },
        "Network.webSocketClosed"(p, e, done) {
            const r = p.requests.get(e.requestId);
            if (r && r.type === "websocket") socketEnd(p, r, e.timestamp, "the WebSocket closed before its handshake was answered", done);
        },
        "Network.responseReceived"(p, e, done) {
            const r = p.requests.get(e.requestId);
            if (!r) return;
            respond(p, r, e.response, e.hasExtraInfo);
            if (r.document && e.timestamp > 0) {
                r.answered = e.timestamp;
                leftBehind(p, r, e, done);
            }
            // An event stream: its record ends at its response, as a WebSocket's handshake does.
            // Only its headers are part of it.
            if (e.response && eventStreaming(e.response) && e.timestamp > 0) {
                r.stream = true;
                p.streams.set(r.id, r);
                end(p, r, e.timestamp, e.response.encodedDataLength, undefined, done);
            }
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
            if (!r || r.ignored !== undefined) return;
            if (e.dataLength > 0) r.decoded += e.dataLength;
            // The body's bytes on the wire as they came, for a request cut off after its
            // response (Chromium's own total comes only with `loadingFinished`).
            if (e.encodedDataLength > 0) r.wire += e.encodedDataLength;
        },
        "Network.loadingFinished"(p, e, done) {
            if (streamEnds(p, e.requestId, done)) return;
            const r = p.requests.get(e.requestId);
            if (!r) return;
            end(p, r, e.timestamp, e.encodedDataLength, undefined, done);
            forget(p, e.requestId);
        },
        "Network.loadingFailed"(p, e, done) {
            // A stream that ended, was cut off or whose page closed: its record has been pushed.
            if (streamEnds(p, e.requestId, done)) return;
            const r = p.requests.get(e.requestId);
            if (!r) return;
            // Cancelled, aborted or blocked by DevTools (`inspector`): no failure of the page. A
            // request the page's own policies blocked (CSP, mixed content, CORP) is one.
            const blockedReason = e.blockedReason && e.blockedReason !== "inspector" ? e.blockedReason : undefined;
            const cancelled = !blockedReason && (e.canceled || !!e.blockedReason
                || e.errorText === "net::ERR_ABORTED" || e.errorText === "net::ERR_BLOCKED_BY_CLIENT");
            // A failure ends the record now: raw headers that might still come do not delay it.
            r.awaiting = false;
            // Blocked by bt (DevTools blocks it, as `Network.setBlockedURLs` and
            // `Fetch.failRequest` do): no sample, and no failure.
            const blocked = e.blockedReason === "inspector" && p.block ? matching(p.block, r.url) : undefined;
            if (blocked !== undefined) {
                p.requests.delete(r.id);
                r.blocked = blocked;
                r.ignored = undefined;
                done.push(r);
                forget(p, e.requestId);
                return;
            }
            if (!cancelled && !e.corsErrorStatus && !blockedReason) r.networkError = e.errorText;
            if (!r.response) {
                // Cancelled or blocked before a response: not a sample. Any other failure is,
                // with the status and headers of a response that arrived and was refused
                // (CORS, CORP): Chromium reports those only as its raw ones.
                if (cancelled) {
                    // A normal cancellation stays silent. The action that owns
                    // this navigation can still report its timeout.
                    if (p.document === r) r.cancelledAt = e.timestamp;
                    p.requests.delete(r.id);
                }
                else {
                    const q = p.extras.get(r.id);
                    if (q && q.length) r.responseExtra = q.shift();
                    finish(p, r, e.timestamp, 0, failure(p, r, e), done);
                }
            } else {
                // Cut off after its response: recorded with that response and the body that
                // came, ending here. Cancelled (the page aborted it, or navigated away) is no
                // failure, but the record says so (`aborted`): its body may be incomplete.
                r.aborted = cancelled;
                const atResponse = r.response.encodedDataLength > 0 ? r.response.encodedDataLength : 0;
                finish(p, r, e.timestamp, atResponse + r.wire, cancelled ? undefined : failure(p, r, e), done);
            }
            forget(p, e.requestId);
        },
    };
    const EVENTS = Object.freeze(Object.keys(handlers));
    function feed(p, method, params, done) {
        const handler = handlers[method];
        return handler && params ? handler(p, params, done) : undefined;
    }

    // A recorded event stream while its request runs.
    const stream = (p, id) => p.streams.get(id);
    // After the handshake was emitted and the stream listener attached, only its
    // id is needed to recognise a later end. A handshake awaiting raw headers
    // still has its record until it is emitted.
    const releaseStream = (p, r) => {
        if (p.streams.get(r.id) === r) p.streams.set(r.id, true);
    };

    // ---- the events of an event stream's body, as an EventSource reads them ----
    // `eventStream()` keeps what a body read so far leaves open; `streamEvents(s, text)` takes
    // the body's next piece of text, cut anywhere, and returns the events it completes: `{
    // eventName, eventId, data }`, as Chromium reports an EventSource's
    // (`Network.eventSourceMessageReceived`). An event's name is `message` without an `event`
    // field; its id is the stream's last id; one without `data` is no event. An event keeps at
    // most `limit` characters of its data as its lines arrive; one cut so is `truncated: true`.
    const eventStream = (limit = Infinity) => ({line: "", cr: false, first: true, name: "", data: undefined, cut: false, id: "", limit});
    const LINE_END = /[\r\n]/g;
    function streamEvents(s, text) {
        const out = [];
        text = String(text);
        if (s.first && text) { s.first = false; if (text[0] === "\uFEFF") text = text.slice(1); }
        let i = 0;
        // A CR that ended the piece before and the LF that starts this one are one line end.
        if (s.cr && text[0] === "\n") i = 1;
        if (text) s.cr = false;
        for (;;) {
            LINE_END.lastIndex = i;
            const m = LINE_END.exec(text);
            if (!m) { s.line += text.slice(i); break; }
            const line = s.line + text.slice(i, m.index);
            s.line = "";
            i = m.index + 1;
            if (m[0] === "\r") {
                if (i === text.length) s.cr = true;
                else if (text[i] === "\n") i++;
            }
            if (line === "") {
                if (s.data !== undefined) {
                    const event = {eventName: s.name || "message", eventId: s.id, data: s.data};
                    if (s.cut) event.truncated = true;
                    out.push(event);
                }
                s.data = undefined; s.name = ""; s.cut = false;
                continue;
            }
            if (line[0] === ":") continue;
            const colon = line.indexOf(":");
            const field = colon < 0 ? line : line.slice(0, colon);
            let value = colon < 0 ? "" : line.slice(colon + 1);
            if (value[0] === " ") value = value.slice(1);
            if (field === "event") s.name = value;
            else if (field === "data") {
                if (s.cut) continue;
                const data = s.data === undefined ? value : s.data + "\n" + value;
                s.cut = data.length > s.limit;
                s.data = s.cut ? data.slice(0, s.limit) : data;
            }
            else if (field === "id" && !value.includes("\0")) s.id = value;
        }
        return out;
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
        const response = resp || wire
            ? `${protocol} ${status}${reason ? " " + reason : ""}\n` + lines((wire && wire.headers) || resp.headers)
            : "";
        let body = typeof r.request.postData === "string" ? r.request.postData : undefined, bodyBase64;
        if (body === undefined && r.request.postDataEntries) {
            const parts = r.request.postDataEntries.filter(e => e.bytes).map(e => e.bytes);
            if (parts.length === 1) bodyBase64 = parts[0];
        }
        const contentType = status !== 304 && resp && resp.mimeType || "";
        return {request, response, body, bodyBase64, bodySize: postBytes(r), contentType};
    }
    const hopId = (p, id, hop) => p.prefix + id + (hop ? ":" + hop : "");
    // The url of the first frame that has one, from the top of the stack through its parents.
    const stackUrl = stack => {
        for (let s = stack; s; s = s.parent) for (const f of s.callFrames || []) if (f.url) return f.url;
        return undefined;
    };
    // Nothing for `other` (a navigation the flow made, among others).
    const initiatorOf = (p, r) => {
        const i = r.initiator, type = i && i.type;
        if (!type || type === "other") return undefined;
        if (type === "preflight") return i.requestId ? {type, requestId: hopId(p, i.requestId, r.serves)} : {type};
        const url = (type === "script" && stackUrl(i.stack)) || i.url;
        return url ? {type, url} : {type};
    };
    // The cookies Chromium sent with it (`associatedCookies` without a reason it was not), without
    // their values: `[]` when its `requestWillBeSentExtraInfo` said it sent none, undefined when
    // that never came. `cookiesBlocked` are those it had but withheld from this request, with why
    // (`[]` for none, undefined when it did not say).
    const blocked = c => !!(c.blockedReasons && c.blockedReasons.length);
    const cookiesOf = r => {
        if (!Array.isArray(r.cookies)) return undefined;
        return r.cookies.filter(c => c && c.cookie && !blocked(c)).map(({cookie: c}) => {
            const out = {name: c.name, domain: c.domain, path: c.path, httpOnly: !!c.httpOnly, secure: !!c.secure};
            if (c.sameSite) out.sameSite = c.sameSite;
            out.session = !!c.session;
            return out;
        });
    };
    const blockedOf = r => {
        if (!Array.isArray(r.cookies)) return undefined;
        return r.cookies.filter(c => c && c.cookie && blocked(c))
            .map(({cookie: c, blockedReasons}) => ({name: c.name, domain: c.domain, path: c.path, reasons: blockedReasons.slice()}));
    };
    function links(p, r) {
        return {
            requestId: hopId(p, r.id, r.hop),
            redirectedFrom: r.redirected ? hopId(p, r.id, r.hop - 1) : undefined,
            initiator: initiatorOf(p, r),
            cookies: cookiesOf(r),
            cookiesBlocked: blockedOf(r),
        };
    }
    return Object.freeze({page, clear, feed, awaited, timeout, details, links, matching, stream, releaseStream, eventStream, streamEvents, EVENTS});
})();
