"use strict";
// Browser flows: what `vu.page()`, `vu.browserContext()` and `vu.browser()` do. Compiled after
// the prelude and the Playwright client, and only when the run has a browser flow.
//
// Per user there is one session: the Playwright connection over the user's WebSocket (owned by
// the engine), the user's browser context and page, and the client's timers. While the user's
// flow scope is open and the session has a connection or timers, the main branch keeps one
// pending `__browserWait` (the pump). It wakes for messages, the earliest timer, or a closed
// connection; it dispatches a bounded batch of messages in arrival order, runs the due timers
// and waits again. Nothing awaits the pump: the engine drops its wait when the scope closes,
// and the scope's close clears the timers, so nothing of one iteration runs in the next.
// Messages that arrive in between stay queued until the next browser call.
//
// A new user can take over the session of a user that ended before it on the same worker
// (`release`, then `__browserAdopt()`): its connection, context and page, and the CDP sessions,
// capture and metrics of the page. Its first browser call resets them to a new user's state
// (`reset`); until that is done, nothing the page does is recorded. A session the reset cannot
// restore (`taint`) is not handed on.
(() => {
    const sessions = new WeakMap();
    let nextTimer = 1;

    const sessionOf = vu => {
        let s = sessions.get(vu);
        if (s) return s;
        s = __browserAdopt();
        if (s) {
            takeOver(s, vu);
            sessions.set(vu, s);
            return s;
        }
        sessions.set(vu, s = {
            vu, conn: null, browser: null, context: null, page: null, closed: undefined,
            // Main-frame navigations of vu.page() since the last low-memory collection.
            navigations: undefined,
            pending: Object.create(null), timers: new Map(), pumpRoot: null, waiting: false,
            // Request capture: open transactions and attempts, pages with a CDP session,
            // finished records not yet handed to the engine, body fetches under way, and the
            // recent changes of what owns its requests (`changed`).
            frames: new Set(), pages: new WeakMap(), out: [], fetching: new Set(), owners: [],
            // Transaction ends: the errors reported in this scope.
            reported: undefined,
            // Page metrics: the pages measured, and per flow scope the frame of what runs
            // outside any transaction.
            // and when the last interaction whose entry is still to come started.
            metricPages: new Set(), outside: undefined, announced: undefined,
            // `block` and `ignore`: the filter of the pages attached last, and in a validation
            // what was blocked or ignored outside any transaction in this scope.
            filter: undefined, unowned: undefined, blockedDocument: undefined,
            // Hand-over: why the context cannot be reset to a new user's state, if it cannot;
            // whether the page crashed; the origins its pages' frames visited; the capture
            // state of its pages; the listeners of its objects that are Playwright's or bt's;
            // the CDP session of each page bt has one of. `handover`: taken over, the reset is to
            // come; `resetting`: what the page does is no one's.
            tainted: undefined, crashed: false, origins: new Set(), captures: new Set(),
            own: new Map(), cdps: new WeakMap(), handover: false, resetting: false,
            // Throttling: what `vu.browserNetwork()` set (undefined: the setting's), the pages
            // bt gave conditions or an identity through their DevTools session, and the
            // contexts whose pages get them.
            network: undefined, targets: new Map(), contexts: new Set(),
            // Page stats, in a validation: the pages measured, the own transaction frames a
            // long frame may have started in, and how many long frames this scope showed.
            statsPages: new Set(), statsFrames: [], longFrames: undefined,
        });
        return s;
    };
    // The user `vu` takes over `s` from the user before it. Nothing of that user's flow scopes
    // is left (`close` ended them); what the page does from here on is no one's until the reset.
    const takeOver = (s, vu) => {
        s.vu = vu;
        s.handover = true;
        s.resetting = true;
        s.timers.clear();
        s.pumpRoot = null;
        s.waiting = false;
        s.frames.clear();
        s.owners = [];
        s.fetching.clear();
        s.out = [];
        s.reported = s.outside = s.announced = s.unowned = s.unownedConsole = s.blockedDocument = undefined;
        for (const ps of s.captures) {
            ps.document = undefined;
            if (ps.sockets) ps.sockets.clear();
            if (ps.streams) { ps.streams.clear(); ps.early.clear(); }
            if (ps.metrics) { ps.metrics.current = undefined; ps.metrics.loads.clear(); }
            if (ps.film) { ps.film.pending = undefined; ps.film.image = ""; }
            // What the page did for the user before is no one's: its totals count from the
            // next reading.
            if (ps.stats) ps.stats = stats.page(true);
        }
        s.statsFrames = [];
        s.longFrames = undefined;
        s.filmed = 0;
        // A new user starts from the setting's throttling; the reset gives the page it.
        s.network = undefined;
    };
    const background = what => new TypeError(`${what} is not available in vu.background: drive the browser from the flow, a vu.parallel branch, setup or teardown`);
    // Playwright's text as results and diagnostics carry it: without ANSI colour codes.
    const ANSI = /\u001b\[[0-9;?]*[ -\/]*[@-~]/g;
    const plain = value => String(value).replace(ANSI, "");
    // The prelude's, before a flow can replace them.
    const decodeBase64 = globalThis.atob, UTF8 = globalThis.TextDecoder;
    const firstLine = e => plain(e && e.message || e).split("\n")[0];
    // The flow context the client runs in, which must be a user's main branch with its scope
    // open.
    const mainContext = what => {
        const c = flowContextGet();
        if (!c || !c.vu || !c.root || c.root.closed) throw __flowError("ScopeClosedError: " + what + " needs an active flow scope");
        if (c.vu.__background) throw background(what);
        return c;
    };

    // ---- the client's timers, per user ----
    const nextDelay = s => {
        let at = Infinity;
        for (const t of s.timers.values()) if (t.at < at) at = t.at;
        return at === Infinity ? -1 : Math.max(0, at - __browserNow());
    };
    const runTimers = s => {
        const now = __browserNow();
        const due = [];
        for (const [id, t] of s.timers) if (t.at <= now) due.push([id, t]);
        due.sort((a, b) => a[1].at - b[1].at || a[0] - b[0]);
        for (const [id, t] of due) {
            if (!s.timers.delete(id)) continue;
            try { t.fn(...t.args); } catch (e) { log.error("browser: a Playwright timer failed: " + plain(e && e.stack || e)); }
        }
    };
    const timers = {
        setTimeout(fn, ms, ...args) {
            if (typeof fn !== "function") throw new TypeError("setTimeout takes a function");
            const c = mainContext("the browser");
            const s = sessionOf(c.vu);
            const id = nextTimer++;
            const delay = Number(ms);
            s.timers.set(id, {at: __browserNow() + (delay > 0 ? delay : 0), fn, args});
            arm(s, c);
            return id;
        },
        clearTimeout(id) {
            const c = flowContextGet();
            const s = c && c.vu && sessions.get(c.vu);
            if (s) s.timers.delete(id);
        },
    };
    // The client reads `timeOrigin` while it loads, when no native can be called; it measures
    // time only with `now()`.
    const clock = freeze({now: () => __browserNow(), timeOrigin: Date.now()});
    const client = globalThis.__btPlaywrightClient(timers.setTimeout, timers.clearTimeout, clock);
    delete globalThis.__btPlaywrightClient;

    // ---- the pump ----
    // A closed scope stops the pump.
    const pumping = (s, root) => !root.closed && s.pumpRoot === root;
    async function pump(s, root) {
        try {
            while (pumping(s, root) && (s.conn || s.timers.size)) {
                s.waiting = true;
                let why;
                try { why = await __browserWait(nextDelay(s)); } finally { s.waiting = false; }
                if (!pumping(s, root)) break;
                if (s.conn) {
                    const messages = __browserDrain();
                    for (let i = 0; i < messages.length; i++) {
                        let message;
                        try { message = JSON.parse(messages[i]); } catch (e) { log.error("browser: unreadable message from the browser server: " + e); continue; }
                        // A failed call's error as the flow and its results see it.
                        const failure = message.error && message.error.error;
                        if (failure) {
                            if (typeof failure.message === "string") failure.message = blockedBy(s, plain(failure.message));
                            if (typeof failure.stack === "string") failure.stack = plain(failure.stack);
                        }
                        try { s.conn.dispatch(message); } catch (e) { log.error("browser: " + plain(e && e.stack || e)); }
                    }
                    // Closed comes after the last message is dispatched: the calls still waiting
                    // fail with the cause, and so does every later one.
                    if (why === "closed") closeSession(s, __browserClosed());
                }
                runTimers(s);
                // Before the flow's continuations run: a request that finished in this batch
                // reaches the engine before the transaction it ran in ends.
                flush(s);
            }
        } finally {
            if (s.pumpRoot === root) s.pumpRoot = null;
        }
    }
    // A navigation whose document a `block` pattern stopped fails with
    // `net::ERR_BLOCKED_BY_CLIENT at <url>`: the message names the pattern.
    const BLOCKED_AT = /net::ERR_BLOCKED_BY_CLIENT at (\S+)/;
    const blockedBy = (s, message) => {
        const block = s.filter && s.filter.block;
        if (!block || !block.length || message.indexOf("ERR_BLOCKED_BY_CLIENT") < 0) return message;
        const m = BLOCKED_AT.exec(message), url = m && m[1].replace(/[.,;:]$/, "");
        if (!m) return message;
        // The URL navigated to, or a redirect of it: the document blocked last.
        let pattern = capture.matching(block, url.split("#")[0]);
        if (pattern === undefined) pattern = s.blockedDocument;
        s.blockedDocument = undefined;
        return pattern === undefined ? message : message.replace(m[0], m[0] + " (blocked by the browser.block pattern `" + pattern + "`)");
    };
    const closeSession = (s, reason) => {
        const conn = s.conn;
        s.closed = reason || "the browser connection closed";
        s.conn = null;
        if (conn) try { conn.close(s.closed); } catch (_) {}
    };
    // Starts the pump in this scope if it is not running here yet; else moves its deadline.
    const arm = (s, c) => {
        if (s.pumpRoot === c.root) {
            if (s.waiting) __browserDeadline(nextDelay(s));
            return;
        }
        if (!s.conn && !s.timers.size) return;
        s.pumpRoot = c.root;
        const previous = flowContextGet();
        // The pump belongs to the scope, not to the transaction, attempt or branch that started it.
        flowContextSet({vu: s.vu, root: c.root, tx: -1, hook: false});
        try { pump(s, c.root).catch(e => log.error("browser: " + plain(e && e.stack || e))); }
        finally { flowContextSet(previous); }
    };

    // ---- setInputFiles: project files and in-memory payloads become buffer payloads ----
    const MIME = {txt: "text/plain", html: "text/html", json: "application/json", csv: "text/csv", png: "image/png",
        jpg: "image/jpeg", jpeg: "image/jpeg", gif: "image/gif", pdf: "application/pdf", zip: "application/zip", bin: "application/octet-stream"};
    const mimeOf = name => MIME[String(name).split(".").pop().toLowerCase()] || "application/octet-stream";
    {
        const {Frame, ElementHandle} = client.classes, PwBuffer = client.Buffer;
        const payloads = files => (Array.isArray(files) ? files : [files]).map(item => {
            if (typeof item === "string") {
                // Read here, inside the project folder, and sent with the call: the browser
                // server may run on another machine.
                const name = item.split(/[\\/]/).pop();
                return {name, mimeType: mimeOf(name), buffer: PwBuffer.from(__browserReadFile(item))};
            }
            if (item !== null && typeof item === "object" && "buffer" in item) {
                const b = item.buffer;
                const buffer = b instanceof PwBuffer ? b : PwBuffer.from(b instanceof ArrayBuffer ? new Uint8Array(b) : b);
                return {name: text(item.name), mimeType: item.mimeType === undefined ? mimeOf(item.name) : text(item.mimeType), buffer};
            }
            return item;
        });
        const frameSet = Frame.prototype.setInputFiles, handleSet = ElementHandle.prototype.setInputFiles;
        Frame.prototype.setInputFiles = function (selector, files, options) {
            try { return frameSet.call(this, selector, payloads(files), options); } catch (e) { return Promise.reject(e); }
        };
        ElementHandle.prototype.setInputFiles = function (files, options) {
            try { return handleSet.call(this, payloads(files), options); } catch (e) { return Promise.reject(e); }
        };
    }

    // ---- request capture: every request a page sends over the network is a request sample ----
    // One CDP session per page (`newCDPSession`, Chromium only) with the Network domain on;
    // `browser-capture.js` turns its events into records. A record belongs to what is open on
    // the user's main branch when the request starts: the open transactions and retry
    // attempts are frames, kept by `open` and `close` below, which the prelude calls from
    // `vu.transaction` and `vu.retry`. With one open leaf frame it is that one; with several
    // (`vu.parallel` branches) their deepest common ancestor; with none, no transaction.
    const capture = globalThis.__btCapture;
    delete globalThis.__btCapture;
    const metrics = globalThis.__btPageMetrics;
    delete globalThis.__btPageMetrics;
    const stats = globalThis.__btPageStats;
    delete globalThis.__btPageStats;
    // `__browserCapture()` flags.
    const CAPTURE = 1, INSPECT = 2, ERROR_DETAILS = 4, METRICS = 16, FILTER = 1024, FILMSTRIP = 2048, ACTIONS = 4096;
    // The page metrics, one flag each from METRICS on, in this order.
    const METRIC_NAMES = ["FCP", "LCP", "CLS", "INP", "DOMContentLoaded", "Load"];
    const LIFECYCLE_METRICS = ["FCP", "DOMContentLoaded", "Load"];
    const selectedMetrics = flags => METRIC_NAMES.filter((_, i) => flags & (METRICS << i));
    // How long a response body may take to arrive; past it the sample goes without.
    const BODY_TIMEOUT = 2000;

    const open = (c, tx, attempt, name, source) => {
        if (!c || !c.vu || c.vu.__background) return undefined;
        const s = sessionOf(c.vu);
        const parent = c.frame && !c.frame.closed ? c.frame : undefined;
        const f = {
            parent, root: c.root, depth: parent ? parent.depth + 1 : 1, children: 0, closed: false,
            // A transaction's own frame (not a retry attempt's); whether a browser call was
            // made in it or in a frame inside; whether it reported.
            ruleSource: tx >= 0 ? source : parent?.ruleSource,
            own: tx >= 0, used: false, reported: false,
            tx: tx >= 0 ? tx : c.tx === undefined ? -1 : c.tx,
            name: name !== undefined ? name : parent ? parent.name : undefined,
            attempt: attempt || c.attempt, pending: null, session: s,
        };
        if (parent) parent.children++;
        s.frames.add(f);
        // A validation's page stats count from here (nothing without a measured page).
        if (f.own && s.statsPages.size) statsOpen(s, f);
        changed(s);
        return f;
    };
    // Closes a frame: `failed` with `error` when its transaction's body threw. When bodies of
    // its requests are still being fetched, the transaction reports an error or a screenshot
    // (`finish`), or an interaction's entry is still to come, the transaction's end is taken
    // now (`__browserTxMark`) and the returned promise waits for them, bodies at most
    // BODY_TIMEOUT, the screenshot and its bounded retry, the entry INTERACTION_WAIT: their
    // samples stay in the transaction and its attempt, and the wait does not count toward its
    // duration. So do a validation's page stats (`statsClose`), at most STATS_TIMEOUT: read
    // before the screenshot is asked for, whose painting is no part of the transaction.
    const close = (f, tx, failed, error) => {
        if (f.closed) return undefined;
        f.closed = true;
        const s = f.session;
        s.frames.delete(f);
        if (f.parent) f.parent.children--;
        if (f.statsOpen !== undefined) f.statsClose = Date.now();
        changed(s);
        const bodies = f.pending && f.pending.size ? [...f.pending] : undefined;
        const report = f.own && !f.reported && f.used;
        if (f.own) consoleDropped(f, f.tx);
        // What was blocked or ignored in a transaction that reports nothing else.
        if (f.filtered && !report && f.own && f.tx >= 0) {
            try { __browserTxEnd(f.tx, JSON.stringify({filtered: tallied(f.filtered)})); }
            catch (e) { log.error("browser: " + (e && e.stack || e)); }
        }
        const measured = f.own && f.used && tx >= 0 && s.statsPages.size > 0 && !s.resetting;
        if (measured) __browserTxMark(tx);
        const read = measured ? statsClose(s, f) : undefined;
        // What it waits for starts now: the screenshot's call is only queued for the pump.
        const ending = report ? finish(s, f, failed, error, SHOT_TIMEOUT) : undefined;
        const entry = f.own && f.used && interacting(s);
        if (!bodies && !ending && !entry && !read) return undefined;
        if (tx >= 0 && !measured) __browserTxMark(tx);
        const waits = bodies ? [Promise.allSettled(bodies).then(() => flush(s))] : [];
        if (read) waits.push(read);
        if (ending) waits.push(ending);
        if (entry) waits.push(settleMetrics(s, INTERACTION_WAIT, false));
        return Promise.all(waits);
    };
    const common = (a, b) => {
        while (a && b && a.depth > b.depth) a = a.parent;
        while (a && b && b.depth > a.depth) b = b.parent;
        while (a && b && a !== b) { a = a.parent; b = b.parent; }
        return a === b ? a : undefined;
    };
    const owner = s => {
        const root = s.vu.__scope;
        let found, first = true;
        for (const f of s.frames) {
            if (f.children || f.root !== root) continue;
            found = first ? f : common(found, f);
            first = false;
        }
        return found;
    };

    // A request belongs to what was open when it started, by Chromium's wall clock (bt's own:
    // the browser runs on this machine), not to what is open when its start is read: that
    // event can come after its transaction ended, or after the next one began. Each change of
    // owner is kept OWNERS_KEPT milliseconds, with the one before them.
    const OWNERS_KEPT = 10000;
    const changed = s => {
        const at = Date.now(), list = s.owners;
        list.push({at, frame: owner(s), root: s.vu.__scope});
        while (list.length > 1 && list[1].at <= at - OWNERS_KEPT) list.shift();
    };
    // The owner at `wallMs`: the current one for a request that started after the last change,
    // or before the changes kept (or without a wall time).
    const ownerAt = (s, wallMs) => {
        const list = s.owners, last = list[list.length - 1];
        if (last && wallMs < last.at && wallMs >= list[0].at) {
            for (let i = list.length - 2; i >= 0; i--) if (list[i].at <= wallMs) return list[i];
        }
        return {frame: owner(s), root: s.vu.__scope};
    };

    // Request samples never fail the flow, its transactions or its retry attempts, a failed
    // main document included: only what the flow throws does (a locator or navigation that
    // times out, a failed check). A sample keeps its own status and error.
    const flush = s => {
        if (!s.out.length) return;
        try { __browserSamples(JSON.stringify(s.out)); s.out = []; }
        catch (e) { if (s.out.length > 10000) s.out = []; }
    };
    const withTimeout = (promise, ms, what) => new Promise((resolve, reject) => {
        const timer = timers.setTimeout(() => reject(new Error(`no ${what} within ${ms} ms`)), ms);
        promise.then(value => { timers.clearTimeout(timer); resolve(value); }, error => { timers.clearTimeout(timer); reject(error); });
    });
    // A finished record, as the engine takes it, with what it belongs to.
    function emit(s, ps, r, flags) {
        const start = r.start;
        // One that started for the user before, or during the reset, is no one's now.
        if (start.vu !== s.vu) return;
        if (r.blocked !== undefined && ps.inspect) tally(s, start, r.blocked, "blocked");
        const sample = r.sample;
        if (!sample) return;
        const frame = start.frame;
        const current = start.root === s.vu.__scope && !start.root.closed;
        sample.tx = current && frame ? frame.tx : -1;
        sample.retry = current && frame && frame.attempt ? frame.attempt.id : -1;
        // A request that finishes after its transaction ended keeps the transaction's name.
        sample.parent = frame ? frame.name : undefined;
        // One that started in an earlier scope (a returning user's page) belongs to none here.
        if (!current) sample.stale = true;
        const inspect = flags & INSPECT || sample.error && flags & ERROR_DETAILS;
        if (!inspect) { s.out.push(sample); return; }
        const d = capture.details(r);
        sample.requestHeaders = d.request;
        sample.responseHeaders = d.response;
        sample.requestBody = d.body;
        sample.requestBodyBase64 = d.bodyBase64;
        sample.requestBodySize = d.bodySize;
        sample.contentType = d.contentType;
        if (flags & INSPECT) {
            sample.ruleSource = frame?.ruleSource;
            Object.assign(sample, capture.links(ps.page, r));
        }
        const status = sample.status;
        // A 304 sent no body: the page used its cached copy, which is not shown.
        if (status === 304) sample.bodyError = "none was sent: the server answered 304 Not Modified and the browser used its cached copy";
        // A response the browser refused (CORS, CORP): it keeps its status and headers only.
        else if (!r.response && r.responseExtra) sample.bodyError = "the browser refused this response (see the error) and keeps no body of it";
        // An event stream's body is still arriving: a validation shows its events instead.
        else if (r.stream) sample.bodyError = "an event stream: its body is its server-sent events, shown as they arrived";
        // Chromium reads a CORS preflight's headers only and keeps no body of it to ask for.
        const preflight = r.type === "preflight" || (r.initiator && r.initiator.type === "preflight");
        if (preflight && !sample.bodyError) sample.bodyError = "a CORS preflight: the browser reads only its headers and keeps no body";
        if (r.timedOut && r.response) sample.bodyError = "navigation timed out before the body finished";
        const bodyless = r.timedOut || !r.response || status === 204 || status === 304 || status >= 300 && status < 400 || r.method === "HEAD"
            || r.type === "websocket" || r.stream || preflight;
        if (bodyless) { s.out.push(sample); return; }
        // Asked for after the request finished, on the pump: the flow does not wait for it,
        // but the transaction's end and the flow's end do, up to BODY_TIMEOUT.
        const fetch = withTimeout(ps.cdp.send("Network.getResponseBody", {requestId: r.id}), BODY_TIMEOUT, "response body").then(
            body => { if (body.base64Encoded) sample.bodyBase64 = body.body; else sample.body = body.body; },
            error => { sample.bodyError = firstLine(error); },
        ).then(() => {
            if (start.vu !== s.vu) return;
            s.fetching.delete(fetch);
            if (frame && frame.pending) frame.pending.delete(fetch);
            s.out.push(sample);
            flush(s);
        });
        s.fetching.add(fetch);
        if (frame) (frame.pending || (frame.pending = new Set())).add(fetch);
    }
    const onEvent = (s, ps, method, params) => {
        // Data chunks never complete a request. Count the bytes and pass any
        // streamed content on in the same listener, without a records array.
        if (method === "Network.dataReceived") {
            capture.feed(ps.page, method, params);
            if (ps.streams?.size) onStream(s, ps, method, params);
            return;
        }
        const done = [];
        const started = capture.feed(ps.page, method, params, done);
        if (started) {
            // While the session is reset for a new user its requests are no one's.
            const at = s.resetting ? undefined : ownerAt(s, started.wall * 1000);
            started.start = at ? {frame: at.frame, root: at.root, vu: s.vu} : {frame: undefined, root: undefined, vu: undefined};
            started.allowedErrors = browserErrorRulesFor(s.vu.vars, started.url);
            // Chromium's wall clock beside its monotonic one, and the page's latest main
            // document: what a page-load mark is placed and counted by.
            if (ps.inspect) {
                if (params.wallTime > 0) ps.wall = params.wallTime - params.timestamp;
                if (started.document) ps.document = started.start;
            }
            // The old document's last reading: its renderer process may go with it.
            if (started.document && ps.stats) statsRead(s, ps);
            if (started.document && ps.film) filmNavigates(s, ps, params.wallTime > 0 ? params.wallTime * 1000 : Date.now());
            if (started.ignored !== undefined && ps.inspect) tally(s, started.start, started.ignored, "ignored");
            // A validation follows the frames of a WebSocket it records.
            if (ps.sockets && started.type === "websocket" && started.ignored === undefined && !s.resetting) {
                ps.sockets.set(started.id, {key: capture.links(ps.page, started).requestId, frames: 0});
            }
        }
        // A validation follows the events of an event stream it records, from its response on.
        if (ps.streams && method === "Network.requestWillBeSent") streamEarly(ps, params);
        else if (ps.streams && method === "Network.responseReceived") follow(s, ps, params.requestId);
        else if (ps.streams && (method === "Network.loadingFinished" || method === "Network.loadingFailed")) {
            ps.early.delete(params.requestId);
            if (!capture.stream(ps.page, params.requestId)) ps.streams.delete(params.requestId);
        }
        if (ps.metrics && method === "Network.requestWillBeSent") onMetric(s, ps, method, params);
        for (const r of done) {
            if (r.start) emit(s, ps, r, ps.flags);
            if (r.stream) capture.releaseStream(ps.page, r);
        }
    };

    // ---- WebSocket frames, in a validation ----
    // Each text or binary message a recorded WebSocket sends or receives, and its close, as a
    // validation event of what is open when it comes (`__browserSocket`), on the browser's wall
    // clock. A socket shows its first SOCKET_FRAMES messages, then one `dropped` marker. A run
    // does not listen for them.
    const SOCKET_EVENTS = ["Network.webSocketFrameSent", "Network.webSocketFrameReceived", "Network.webSocketClosed"];
    const SOCKET_FRAMES = 2000;
    const socketEvent = (s, record) => {
        const frame = owner(s);
        // Behind the samples that finished before it, the socket's handshake among them.
        flush(s);
        // Outside a flow scope (a page closed after it) there is nowhere to show it.
        try { __browserSocket(frame ? frame.tx : -1, JSON.stringify(record)); } catch (_) {}
    };
    const onSocket = (s, ps, method, e) => {
        const socket = ps.sockets.get(e.requestId);
        if (!socket) return;
        const offset = ps.page.offset !== undefined ? ps.page.offset : ps.wall;
        const epochMs = e.timestamp > 0 && offset !== undefined ? (e.timestamp + offset) * 1000 : Date.now();
        if (method === "Network.webSocketClosed") {
            ps.sockets.delete(e.requestId);
            socketEvent(s, {type: "webSocketClosed", requestId: socket.key, epochMs});
            return;
        }
        const f = e.response;
        // Messages only: no ping, pong or close frames.
        if (!f || (f.opcode !== 1 && f.opcode !== 2) || socket.frames > SOCKET_FRAMES) return;
        const direction = method === "Network.webSocketFrameSent" ? "sent" : "received";
        if (++socket.frames > SOCKET_FRAMES) {
            socketEvent(s, {type: "webSocketFrame", requestId: socket.key, direction, dropped: true, epochMs});
            return;
        }
        socketEvent(s, {type: "webSocketFrame", requestId: socket.key, direction, opcode: f.opcode,
            data: String(f.payloadData == null ? "" : f.payloadData), epochMs});
    };
    // ---- server-sent events, in a validation ----
    // Each event a recorded event stream receives, as a `serverSentEvent` validation event of
    // what is open when it comes (`__browserSocket`, as a WebSocket's frames), on the browser's
    // wall clock: `{ requestId, eventName, eventId, data }`. A stream shows its first
    // SOCKET_FRAMES events, then one `dropped` marker. An EventSource's events are Chromium's
    // (`Network.eventSourceMessageReceived`). A fetch or XHR that reads an event stream gets
    // none of those: its body is streamed to DevTools as it arrives
    // (`Network.streamResourceContent`, then `data` on `Network.dataReceived`) and read here as
    // an EventSource would; what arrived before its response was handled is in the reply. One
    // whose body cannot be streamed shows its connection only, with a `dropped` marker. A run
    // does not listen for them.
    //
    // With the bodies kept in the browser process (`Network.configureDurableMessages`, which a
    // validation turns on) Chromium 159 leaves that reply empty: what came before it is lost.
    // So a fetch or XHR that asks for an event stream (`Accept: text/event-stream`) is streamed
    // from its request on (`streamEarly`); its body stays available as any other's. What came
    // before that took effect (a server that answers at once, or a fetch that did not ask for
    // a stream) is not shown, and a warning says so.
    const STREAM_EVENTS = ["Network.eventSourceMessageReceived"];
    const ASKS_FOR_STREAM = /text\/event-stream/i;
    const streamEarly = (ps, e) => {
        if ((e.type !== "Fetch" && e.type !== "XHR") || e.redirectResponse) return;
        const headers = (e.request && e.request.headers) || {};
        if (!Object.keys(headers).some(k => k.toLowerCase() === "accept" && ASKS_FOR_STREAM.test(String(headers[k])))) return;
        const started = ps.cdp.send("Network.streamResourceContent", {requestId: e.requestId});
        // A request that turns out to be no stream only had its body sent along as it came.
        started.catch(() => {});
        ps.early.set(e.requestId, started);
    };
    const follow = (s, ps, id) => {
        const r = capture.stream(ps.page, id);
        if (!r || !r.start || r.start.vu !== s.vu || r.ignored !== undefined || ps.streams.has(id)) return;
        const name = r.name;
        const st = {key: capture.links(ps.page, r).requestId, events: 0};
        ps.streams.set(id, st);
        if (r.type === "eventsource") return;
        // Bytes up to the last line end, as text; the rest waits for the next piece.
        st.body = capture.eventStream(STREAM_EVENT);
        st.bytes = "";
        st.pending = [];
        const early = ps.early.get(id);
        ps.early.delete(id);
        (early || ps.cdp.send("Network.streamResourceContent", {requestId: id})).then(
            reply => {
                const pending = st.pending;
                st.pending = undefined;
                if (!reply.bufferedData && st.missed) log.warn(`browser: the events of ${name} in its first ${st.missed} bytes are not shown: they came before bt could read them`);
                read(s, ps, st, reply.bufferedData, undefined);
                for (const [data, timestamp] of pending) read(s, ps, st, data, timestamp);
            },
            error => {
                st.pending = undefined;
                if (ps.streams.get(id) !== st) return;
                log.warn(`browser: the events of ${name} are not shown: ${firstLine(error)}`);
                streamEvent(s, ps, st, {dropped: true}, undefined);
            });
    };
    // The longest line of a fetch stream's body that is read, and the most of an event's data
    // kept while it arrives: the engine shows at most 64 KiB of it.
    const STREAM_LINE = 1 << 20, STREAM_EVENT = 64 << 10;
    // A piece of a fetch stream's body, base64 as DevTools gives it. A line end is never part
    // of a UTF-8 sequence: the bytes up to the last one are whole text.
    const read = (s, ps, st, data, timestamp) => {
        if (!data || st.events > SOCKET_FRAMES) return;
        st.bytes += decodeBase64(data);
        const end = Math.max(st.bytes.lastIndexOf("\n"), st.bytes.lastIndexOf("\r")) + 1;
        if (!end) {
            if (st.bytes.length > STREAM_LINE) { st.bytes = ""; streamEvent(s, ps, st, {dropped: true}, timestamp); }
            return;
        }
        const bytes = new Uint8Array(end);
        for (let i = 0; i < end; i++) bytes[i] = st.bytes.charCodeAt(i);
        st.bytes = st.bytes.slice(end);
        for (const event of capture.streamEvents(st.body, new UTF8().decode(bytes))) streamEvent(s, ps, st, event, timestamp);
    };
    const streamEvent = (s, ps, st, event, timestamp) => {
        if (st.events > SOCKET_FRAMES) return;
        const offset = ps.page.offset !== undefined ? ps.page.offset : ps.wall;
        const epochMs = timestamp > 0 && offset !== undefined ? (timestamp + offset) * 1000 : Date.now();
        if (++st.events > SOCKET_FRAMES || event.dropped) {
            st.events = SOCKET_FRAMES + 1;
            socketEvent(s, {type: "serverSentEvent", requestId: st.key, dropped: true, epochMs});
            return;
        }
        const record = {type: "serverSentEvent", requestId: st.key, eventName: String(event.eventName || "message"),
            eventId: String(event.eventId == null ? "" : event.eventId), data: String(event.data == null ? "" : event.data), epochMs};
        // Cut while it arrived: the engine marks one it cuts itself.
        if (event.truncated) record.truncated = true;
        socketEvent(s, record);
    };
    const onStream = (s, ps, method, e) => {
        const st = ps.streams.get(e.requestId);
        if (!st) return;
        if (method === "Network.eventSourceMessageReceived") { streamEvent(s, ps, st, e, e.timestamp); return; }
        if (!st.body) return;
        // Bytes that came before streaming did and without their data.
        if (!e.data) { if (st.pending && e.dataLength > 0) st.missed = (st.missed || 0) + e.dataLength; return; }
        if (st.pending) st.pending.push([e.data, e.timestamp]);
        else read(s, ps, st, e.data, e.timestamp);
    };
    // Network buffers Chromium keeps for `getResponseBody`: none when no body is fetched.
    const buffers = flags => flags & INSPECT ? {maxTotalBufferSize: 64 << 20, maxResourceBufferSize: 16 << 20}
        : flags & ERROR_DETAILS ? {maxTotalBufferSize: 8 << 20, maxResourceBufferSize: 1 << 20}
        : {maxTotalBufferSize: 0, maxResourceBufferSize: 0};
    // Time the public call, including Playwright's own waits. Page and Locator delegate
    // to Frame. Suppress those nested calls in this async branch only.
    const actionMethods = [
        "goto", "reload", "goBack", "goForward", "setContent",
        "click", "dblclick", "tap", "hover", "fill", "clear", "press", "pressSequentially",
        "type", "check", "uncheck", "setChecked", "selectOption", "setInputFiles",
        "focus", "blur", "dragTo", "dragAndDrop", "selectText", "scrollIntoViewIfNeeded",
        "dispatchEvent", "waitFor", "waitForURL", "waitForLoadState", "waitForNavigation",
        "waitForSelector", "waitForFunction", "waitForRequest", "waitForResponse", "_expect",
    ];
    // Calls that wait for a navigation that may have begun before them.
    const navigationWaits = new Set(["waitForNavigation", "waitForURL", "waitForLoadState"]);
    const navigationMethods = new Set(["goto", "reload", "goBack", "goForward", ...navigationWaits]);
    const possibleNavigation = new Set([...navigationMethods, "click", "dblclick", "tap", "press", "check", "uncheck", "setChecked"]);
    const navigationTarget = (method, args) => {
        const match = method === "waitForURL" ? args[0] : args[0]?.url;
        // The Playwright matcher resets lastIndex. Preserve the flow's RegExp state.
        if (match instanceof RegExp) return new RegExp(match.source, match.flags);
        if (typeof match !== "function") return match;
        // Never replay a flow predicate for diagnostics. A pending URL that
        // Playwright hasn't tested yet cannot be attributed to this wait.
        let accepted;
        const observe = url => {
            const href = url.href;
            const result = match(url);
            if (result) accepted = href;
            return result;
        };
        args[0] = method === "waitForURL" ? observe : {...args[0], url: observe};
        return url => url.href === accepted;
    };
    // `since`: when the call was made. The document it waited for is found by that, not by the
    // transaction open now: in parallel branches a request belongs to what encloses them.
    const navigationTimeout = (c, receiver, method, error, since, target) => {
        if (c.root.closed || error?.name !== "TimeoutError") return;
        const message = plain(error.message);
        if (!navigationMethods.has(method) && !message.includes("waiting for scheduled navigations to finish")) return;
        // A navigation of an iframe is no main document's.
        if (navigationMethods.has(method) && typeof receiver.parentFrame === "function" && receiver.parentFrame()) return;
        const waits = navigationWaits.has(method);
        // `waitForLoadState`, which `waitForURL` turns to once the URL matches, waits for the
        // document the page is on; its error does not name a navigation.
        const loads = waits && !message.includes("waiting for navigation");
        const s = sessions.get(c.vu);
        const page = typeof receiver.page === "function" ? receiver.page() : receiver;
        for (const ps of s.captures) {
            if (ps.tab !== page) continue;
            const r = capture.awaited(ps.page, since, waits, loads);
            if (!r || r.start?.root !== c.root) continue;
            // A wait can expire while the tab is loading an unrelated document.
            // Leave that request open so its own network result is recorded.
            if (target !== undefined && !client.urlMatches(page.context()._options.baseURL, r.url, target)) continue;
            const done = [];
            capture.timeout(ps.page, r, Date.now(), "Navigation timeout: " + firstLine(error), done);
            for (const record of done) emit(s, ps, record, ps.flags);
            flush(s);
        }
    };
    const timed = new WeakSet();
    const timeMethods = (object, methods, prefix = "") => {
        const proto = typeof object === "function" ? object.prototype : Object.getPrototypeOf(object);
        if (timed.has(proto)) return;
        timed.add(proto);
        for (const method of methods) {
            const original = proto[method];
            if (typeof original !== "function") continue;
            proto[method] = function (...args) {
                const c = flowContextGet();
                if (internal || !c?.vu || c.root.closed || c.inAction || sessions.get(c.vu)?.resetting)
                    return original.apply(this, args);
                const flags = __browserCapture(), timing = flags & ACTIONS;
                if (!timing && (!(flags & CAPTURE) || !possibleNavigation.has(method))) return original.apply(this, args);
                const since = Date.now();
                const target = method === "waitForURL" || method === "waitForNavigation"
                    ? navigationTarget(method, args) : undefined;
                const failed = error => {
                    try { navigationTimeout(c, this, method, error, since, target); }
                    catch (e) { log.warn("browser: navigation detail: " + firstLine(e)); }
                    throw error;
                };
                if (!timing) {
                    // A Page delegates to Frame and waitForURL may delegate to
                    // waitForLoadState. Only the outer call knows the URL filter.
                    let value;
                    flowContextSet({...c, inAction: true});
                    try { value = original.apply(this, args); }
                    finally { flowContextSet(c); }
                    return typeof value?.then === "function" ? value.then(undefined, failed) : value;
                }
                // Only positions cross the bridge. Selectors, URLs and input values may
                // contain secrets or change with every iteration.
                let site = "";
                try {
                    const stack = new Error().stack;
                    site = stack.match(/bt-flow\.js:\d+:\d+/g)?.join("\n")
                        || stack.split("\n")[2]?.match(/<anonymous>:\d+:\d+/)?.[0] || "";
                } catch (_) {}
                const assertion = method === "_expect";
                const name = assertion ? "expect" : prefix + method;
                const start = __browserNow();
                const report = ok => {
                    if (!c.root.closed) __browserAction(c.tx ?? -1, c.attempt?.id ?? -1,
                        name, site, __browserNow() - start, ok);
                };
                let result;
                flowContextSet({...c, inAction: true});
                try { result = original.apply(this, args); }
                catch (error) { report(false); throw error; }
                finally { flowContextSet(c); }
                const complete = value => {
                    report(!assertion || value?.matches !== !!args[1]?.isNot);
                    return value;
                };
                if (typeof result?.then !== "function") return complete(result);
                return result.then(complete, error => { report(false); return failed(error); });
            };
        }
    };
    const timeActions = page => {
        timeMethods(page, actionMethods);
        timeMethods(page.mainFrame(), actionMethods);
        timeMethods(page.locator("body"), actionMethods);
        timeMethods(client.classes.ElementHandle, actionMethods);
        timeMethods(page.keyboard, ["down", "up", "insertText", "type", "press"], "keyboard.");
        timeMethods(page.mouse, ["move", "down", "up", "click", "dblclick", "wheel"], "mouse.");
        timeMethods(page.touchscreen, ["tap"], "touchscreen.");
    };

    // Attaches a CDP session to a page. A page from `newPage` is attached before `newPage`
    // returns, so none of its requests is missed. A page the page opens itself (a popup) is
    // attached when Playwright reports it: the requests it made before that are not seen.
    // With `block` or `ignore` patterns, the page's session also blocks: see `filtering`.
    // `identity`: the page is to identify as the regular Chrome the browser is (see `identify`).
    const attach = (s, page, identity) => {
        let attached = s.pages.get(page);
        if (attached) return attached;
        attached = (async () => {
            const flags = __browserCapture();
            if (flags & (ACTIONS | CAPTURE)) timeActions(page);
            const filter = flags & FILTER ? filterOf(s) : undefined;
            // A browser known to have no headless identity needs nothing of it.
            if (identity && identities.get(identityKey(s)) === null) identity = false;
            const throttled = networkOf(s) !== null;
            if (!identity && !throttled && !(flags & (CAPTURE | FILTER))) return;
            const cdp = await own(() => page.context().newCDPSession(page));
            // A reset clears the context through it.
            s.cdps.set(page, cdp);
            const t = targetOf(s, page, cdp);
            // Side by side with what capture sends, before the page is used.
            const identified = t.identified = identity ? identityOf(s, cdp).then(found => found && identify(t, found))
                .catch(e => log.warn("browser: a page keeps the browser's headless identity: " + firstLine(e))) : undefined;
            const conditioned = throttled ? condition(s, t).catch(e => log.warn("browser: a page is not throttled: " + firstLine(e))) : undefined;
            if (!(flags & CAPTURE)) {
                await Promise.all([filtering(s, cdp, filter, false), identified, conditioned]);
                return;
            }
            await capturing(s, page, cdp, flags, filter);
            await Promise.all([identified, conditioned]);
        })().catch(e => log.warn("browser: " + (__browserCapture() & CAPTURE ? "requests of a page are not recorded" : "requests of a page are not blocked") + ": " + firstLine(e)));
        s.pages.set(page, attached);
        return attached;
    };
    // Pages with a CDP session so far: a validation's request ids start with the page's number.
    let capturedPages = 0;
    const capturing = async (s, page, cdp, flags, filter) => {
        const prefix = flags & INSPECT ? `p${++capturedPages}:` : "";
        // A reset can hand the page only to a session with identical capture flags.
        // Avoid crossing into Rust to rebuild the metric mask for every response.
        const inspect = !!(flags & INSPECT);
        const ps = {cdp, tab: page, page: capture.page(undefined, filter, prefix, inspect), flags, inspect};
        s.captures.add(ps);
        for (const event of capture.EVENTS) cdp.on(event, params => {
            try { onEvent(s, ps, event, params); } catch (e) { log.error("browser: " + event + ": " + (e && e.stack || e)); }
        });
        if (flags & INSPECT) {
            ps.sockets = new Map();
            for (const event of SOCKET_EVENTS) cdp.on(event, params => {
                try { onSocket(s, ps, event, params); } catch (e) { log.error("browser: " + event + ": " + (e && e.stack || e)); }
            });
            ps.streams = new Map();
            // Streaming started at the request (`streamEarly`), by request id.
            ps.early = new Map();
            for (const event of STREAM_EVENTS) cdp.on(event, params => {
                try { onStream(s, ps, event, params); } catch (e) { log.error("browser: " + event + ": " + (e && e.stack || e)); }
            });
        }
        // In this order: no request is seen before the main frame is known.
        ps.page.mainFrame = (await cdp.send("Page.getFrameTree")).frameTree.frame.id;
        await cdp.send("Network.enable", {...buffers(flags), maxPostDataSize: 65536});
        // A validation also keeps the bodies in the browser process. The renderer's copy holds
        // only what the page read, and goes when the page navigates; Chromium falls back to its
        // cache, which has nothing of a `no-store` response. So a response the page never read
        // or that finished just before a navigation would show no body. A Chromium without the
        // command shows what the renderer kept, as before.
        if (flags & INSPECT) await cdp.send("Network.configureDurableMessages", buffers(flags)).catch(() => {});
        if (filter) await filtering(s, cdp, filter, true);
        if (flags & INSPECT) await Promise.all([marks(s, ps), consoleOf(s, ps), statsOf(s, ps, page)]);
        const selected = selectedMetrics(flags);
        if (selected.length) await measure(s, ps, selected);
        if (flags & FILMSTRIP) await filmstrip(s, ps, page);
        page.once("close", () => {
            s.captures.delete(ps);
            // Its sockets close with it.
            if (ps.sockets) for (const socket of ps.sockets.values()) socketEvent(s, {type: "webSocketClosed", requestId: socket.key, epochMs: Date.now()});
            if (ps.sockets) ps.sockets.clear();
            if (ps.streams) { ps.streams.clear(); ps.early.clear(); }
            capture.clear(ps.page);
            if (ps.metrics) { finalise(s, ps); s.metricPages.delete(ps); }
            if (ps.film) filmEnds(s, ps);
            s.statsPages.delete(ps);
        });
    };

    // ---- the filmstrip, in a validation with `--filmstrip` ----
    // What each page shows as the flow runs, as `filmstripFrame` validation events of what is
    // open when the page shows it (`__browserFrame`). Chromium's screencast on the page's own
    // DevTools session (`Page.startScreencast`) sends a JPEG each time the page presents a new
    // frame, and nothing while it shows the same; it waits for each to be acknowledged, which
    // is done at once. Each frame carries when it was presented, on the browser's wall clock,
    // which its requests' times are on too. The screencast follows the page across its
    // navigations, also to another site's process. Frames are scaled to fit FILM_SIZE pixels;
    // at most one is shown per FILM_INTERVAL ms: the first that comes, then the last of those
    // that came meanwhile, so what a page settles on is always shown. A frame like the one
    // shown before is left out. A user shows at most FILM_FRAMES, then one `dropped` marker.
    //
    // A new page shows the empty document it was opened with until it first navigates, which
    // may be well after the flow made it, in transactions that do other things. So its frames
    // start at its first navigation: when its first main document is requested (a navigation
    // without a request, such as to a `data:` URL, when it commits), or when what it shows is
    // no longer that empty document (`setContent`, or a script that writes into it), which
    // each frame before then is checked for (FILM_DRAWN, in the page). What it showed last
    // before then shows at that moment, as where the page started from.
    const FILM_SIZE = 480, FILM_QUALITY = 60, FILM_INTERVAL = 100, FILM_FRAMES = 600;
    // True unless the page's document is the empty one a new page opens with
    // (`<html><head></head><body></body></html>`, nothing in it, no attributes or style sheets).
    const FILM_DRAWN = `(() => { const d = document.documentElement, h = document.head, b = document.body;
        return !d || !h || !b || d.childNodes.length !== 2 || h.childNodes.length > 0 || b.childNodes.length > 0
            || d.attributes.length + h.attributes.length + b.attributes.length > 0 || document.adoptedStyleSheets.length > 0; })()`;
    const filmstrip = async (s, ps, page) => {
        // A popup may have navigated before it is seen.
        const film = ps.film = {pending: undefined, timer: undefined, image: "", navigated: page.url() !== "about:blank", blank: undefined,
            checking: false, recheck: false};
        page.on("framenavigated", frame => {
            if (frame !== page.mainFrame()) return;
            try { filmNavigates(s, ps, Date.now()); } catch (error) { log.error("browser: framenavigated: " + (error && error.stack || error)); }
        });
        ps.cdp.on("Page.screencastFrame", e => {
            ps.cdp.send("Page.screencastFrameAck", {sessionId: e.sessionId}).catch(() => {});
            try { filmFrame(s, ps, film, e); } catch (error) { log.error("browser: Page.screencastFrame: " + (error && error.stack || error)); }
        });
        await ps.cdp.send("Page.startScreencast", {format: "jpeg", quality: FILM_QUALITY, maxWidth: FILM_SIZE, maxHeight: FILM_SIZE});
    };
    const filmFrame = (s, ps, film, e) => {
        // What the page shows while it is reset for a new user is no one's.
        if (s.resetting || !e.data || (s.filmed || 0) > FILM_FRAMES) return;
        const m = e.metadata || {};
        const frame = {image: e.data, width: m.deviceWidth, height: m.deviceHeight,
            epochMs: m.timestamp > 0 ? m.timestamp * 1000 : Date.now()};
        if (!film.navigated) { film.blank = frame; filmDrawn(s, ps, film); return; }
        filmShow(s, ps, film, frame);
    };
    // A frame before the first navigation: whether the page shows more than its empty
    // document, asked once at a time (a frame that comes meanwhile asks again after).
    const filmDrawn = (s, ps, film) => {
        if (film.checking) { film.recheck = true; return; }
        film.checking = true;
        film.recheck = false;
        ps.cdp.send("Runtime.evaluate", {expression: FILM_DRAWN, returnByValue: true}).then(
            reply => {
                film.checking = false;
                if (film.navigated) return;
                const blank = film.blank;
                if (reply && reply.result && reply.result.value === true && blank) filmNavigates(s, ps, blank.epochMs);
                else if (film.recheck) filmDrawn(s, ps, film);
            },
            // The page closed or navigated meanwhile: its navigation decides.
            () => { film.checking = false; },
        );
    };
    const filmNavigates = (s, ps, epochMs) => {
        const film = ps.film;
        if (film.navigated) return;
        film.navigated = true;
        const blank = film.blank;
        film.blank = undefined;
        if (blank && !s.resetting) filmShow(s, ps, film, {...blank, epochMs: Math.max(blank.epochMs, epochMs)});
    };
    const filmShow = (s, ps, film, frame) => {
        if (film.timer !== undefined && s.timers.has(film.timer)) { film.pending = frame; return; }
        // The flow scope the wait was in closed, and its timers with it: the frame held back
        // still shows, at its own time.
        if (film.pending) showFrame(s, ps, film, film.pending);
        film.pending = undefined;
        showFrame(s, ps, film, frame);
        filmWait(s, ps, film);
    };
    const filmWait = (s, ps, film) => {
        film.timer = undefined;
        try {
            film.timer = timers.setTimeout(() => {
                film.timer = undefined;
                const frame = film.pending;
                film.pending = undefined;
                if (!frame || s.resetting) return;
                showFrame(s, ps, film, frame);
                filmWait(s, ps, film);
            }, FILM_INTERVAL);
        } catch (_) { /* Outside a flow scope: the next frame shows at once. */ }
    };
    const showFrame = (s, ps, film, frame) => {
        if (frame.image === film.image) return;
        const n = s.filmed = (s.filmed || 0) + 1;
        if (n > FILM_FRAMES) frame = {dropped: true, epochMs: frame.epochMs};
        else film.image = frame.image;
        const owned = owner(s);
        try { __browserFrame(owned ? owned.tx : -1, JSON.stringify({page: ps.page.prefix.slice(0, -1), ...frame})); }
        catch (e) { log.warn("browser: a filmstrip frame is not shown: " + firstLine(e)); }
    };
    // The flow's end waits FILM_SETTLE ms for the frames its last step made the pages present:
    // they are still on their way, and one that comes after the scope closed is never seen.
    // Then the frames held back show.
    const FILM_SETTLE = 250;
    const settleFilm = s => new Promise(resolve => {
        const done = () => { for (const ps of s.captures) if (ps.film) filmEnds(s, ps); resolve(); };
        try { timers.setTimeout(done, FILM_SETTLE); } catch (_) { done(); }
    });
    // The iteration ends: the frames held back show, as the scope's timers go with it.
    const finishFilm = vu => {
        const s = sessions.get(vu);
        if (!s) return;
        for (const ps of s.captures) if (ps.film) filmEnds(s, ps);
    };
    // A page that closes shows the frame it held back.
    const filmEnds = (s, ps) => {
        const film = ps.film;
        if (film.timer !== undefined) timers.clearTimeout(film.timer);
        film.timer = undefined;
        if (film.pending && !s.resetting) showFrame(s, ps, film, film.pending);
        film.pending = undefined;
    };

    // ---- identity: a headless browser reports the regular Chrome it is ----
    // Chromium's headless shell names itself `HeadlessChrome` in its user agent and in its
    // client hints (`Sec-CH-UA`, `navigator.userAgentData`); the same build headed reports
    // `Chrome/<major>.0.0.0` and the brands `Chromium` and its GREASE brand. A page of a context
    // without its own `userAgent` gets the headed values, on its DevTools session before it is
    // used (`Emulation.setUserAgentOverride`, which covers its frames in its own process and its
    // dedicated workers), and the targets Chromium runs apart from it, out-of-process iframes,
    // service workers and shared workers, get them as they start: the page's session
    // auto-attaches to them (non-flat, so they are reached through it) and they wait for them.
    //
    // The values come from the browser itself, once per browser and isolate: its user agent
    // (`Browser.getVersion`); when that names a headless browser, what a document reports of the
    // platform (`getHighEntropyValues`, which only a secure context has), in a page of a context
    // of its own at an https URL that never reaches the network (`Fetch.fulfillRequest`).
    // Undefined while not known, null for a browser that has no headless identity (headed).
    const identities = new Map();
    const identityKey = s => s.browser ? s.browser._guid : undefined;
    const PROBE_URL = "https://identity.bt.invalid/";
    const PROBE_SCRIPT = `(async () => { const d = navigator.userAgentData; return JSON.stringify({ua: navigator.userAgent,
        high: d && await d.getHighEntropyValues(["architecture", "bitness", "formFactors", "fullVersionList", "model", "platformVersion", "uaFullVersion", "wow64"])}); })()`;
    const identityOf = (s, cdp) => {
        const key = identityKey(s);
        if (identities.has(key)) return Promise.resolve(identities.get(key));
        return once(s, "identity", async () => {
            let found = null;
            try {
                const version = cdp ? await cdp.send("Browser.getVersion") : undefined;
                if (!cdp || /Headless/.test(version && version.userAgent || "")) found = await probe(s);
            } catch (e) {
                log.warn("browser: the browser's regular identity is not known, its pages keep its headless one: " + firstLine(e));
            }
            identities.set(key, found);
            return found;
        });
    };
    const probe = async s => {
        const made = await s.newContext.call(s.browser);
        try {
            const page = await made.newPage();
            const cdp = await made.newCDPSession(page);
            cdp.on("Fetch.requestPaused", e => {
                cdp.send("Fetch.fulfillRequest", {requestId: e.requestId, responseCode: 200,
                    responseHeaders: [{name: "Content-Type", value: "text/html"}], body: ""}).catch(() => {});
            });
            await cdp.send("Fetch.enable", {patterns: [{urlPattern: PROBE_URL}]});
            await cdp.send("Page.navigate", {url: PROBE_URL});
            const {result} = await cdp.send("Runtime.evaluate", {expression: PROBE_SCRIPT, awaitPromise: true, returnByValue: true});
            return regular(JSON.parse(result && result.value || "{}"));
        } finally {
            made.close().catch(() => {});
        }
    };
    // The brands without the headless one, in the order the headed build lists them: Chromium
    // orders its brand list by a permutation seeded with the major version, for two brands
    // (GREASE, Chromium) the GREASE brand last for an odd major and first for an even one.
    const regularBrands = (list, major) => {
        const rest = (list || []).filter(b => !/Headless/i.test(b.brand));
        const chromium = rest.find(b => b.brand === "Chromium"), grease = rest.find(b => b !== chromium);
        if (rest.length !== 2 || !chromium) return rest;
        return major % 2 ? [chromium, grease] : [grease, chromium];
    };
    // What the headed build reports, from what the headless one does: null when it reports no
    // headless identity.
    const regular = seen => {
        const m = /HeadlessChrome\/(\d+)[\d.]*/.exec(seen.ua || "");
        const h = seen.high;
        if (!m || !h) return null;
        const major = Number(m[1]);
        const metadata = {
            brands: regularBrands(h.brands, major), fullVersionList: regularBrands(h.fullVersionList, major),
            fullVersion: h.uaFullVersion, platform: h.platform, platformVersion: h.platformVersion,
            architecture: h.architecture, model: h.model, mobile: !!h.mobile, bitness: h.bitness, wow64: !!h.wow64,
        };
        if (Array.isArray(h.formFactors)) metadata.formFactors = h.formFactors;
        return {userAgent: seen.ua.replace(m[0], `Chrome/${major}.0.0.0`), userAgentMetadata: metadata};
    };
    // Auto-attaching to what runs apart from the page: dedicated workers take the identity of
    // their page or frame by themselves and are left out.
    const AUTO_ATTACH = {autoAttach: true, waitForDebuggerOnStart: true, flatten: false,
        filter: [{type: "worker", exclude: true}, {type: "browser", exclude: true}, {type: "tab", exclude: true}, {}]};
    let childMessage = 0;
    // What bt gives a page through its DevTools session `cdp`, and the targets reached through
    // it (`children`, each with `send` and `on`): its identity (`override`), its network
    // conditions (see `condition`). `identified`: the identity is being given.
    const targetOf = (s, page, cdp) => {
        let t = s.targets.get(page);
        if (t) return t;
        s.targets.set(page, t = {page, cdp, context: page.context(), key: identityKey(s), override: undefined, identified: undefined,
            attaching: undefined, children: new Set(), conditioned: false, conditions: null, offline: false});
        page.once("close", () => s.targets.delete(page));
        return t;
    };
    const identify = (t, override) => {
        t.override = override;
        return Promise.all([t.cdp.send("Emulation.setUserAgentOverride", override), t.attaching || (t.attaching = autoAttach(t, t.cdp))]);
    };
    // `channel`: the page's session, or a frame's reached through it (`send`, `on`). Each
    // target gets what the page has when it starts, before it runs.
    const autoAttach = (t, channel) => {
        const children = new Map();
        channel.on("Target.attachedToTarget", e => {
            const sessionId = e.sessionId, type = e.targetInfo && e.targetInfo.type;
            const send = (method, params) => channel.send("Target.sendMessageToTarget",
                {sessionId, message: JSON.stringify({id: ++childMessage, method, params})}).catch(() => {});
            const handlers = new Map();
            const child = {send, on: (event, fn) => handlers.set(event, [...(handlers.get(event) || []), fn]), handlers};
            children.set(sessionId, child);
            t.children.add(child);
            if (type === "iframe") {
                // A frame in a process of its own: its own frames and workers too.
                if (t.override) send("Emulation.setUserAgentOverride", t.override);
                autoAttach(t, child).catch(() => {});
            } else if (t.override) {
                send("Network.setUserAgentOverride", t.override);
            }
            if (t.conditioned) conditionChild(t, child);
            send("Runtime.runIfWaitingForDebugger", {});
        });
        channel.on("Target.detachedFromTarget", e => { t.children.delete(children.get(e.sessionId)); children.delete(e.sessionId); });
        channel.on("Target.receivedMessageFromTarget", e => {
            const child = children.get(e.sessionId);
            if (!child) return;
            let message;
            try { message = JSON.parse(e.message); } catch (_) { return; }
            for (const fn of message.method && child.handlers.get(message.method) || []) {
                try { fn(message.params); } catch (error) { log.error("browser: " + message.method + ": " + (error && error.stack || error)); }
            }
        });
        return channel.send("Target.setAutoAttach", AUTO_ATTACH);
    };
    // `context.request` (Playwright's API client) sends the user agent its pages send; without
    // one it would send the browser's own.
    const identifyRequests = (s, context) => {
        const request = context.request;
        if (!request || typeof request._innerFetch !== "function") return;
        const inner = request._innerFetch;
        request._innerFetch = async function (options = {}) {
            const found = await identityOf(s);
            if (found) {
                const headers = options.headers || (options.request ? options.request.headers() : undefined) || {};
                if (!Object.keys(headers).some(name => name.toLowerCase() === "user-agent")) {
                    options = {...options, headers: {...headers, "user-agent": found.userAgent}};
                }
            }
            return inner.call(this, options);
        };
    };
    // ---- network conditions: `browser.network` and `vu.browserNetwork()` ----
    // Throttling as Chrome DevTools does it, on each page's own DevTools session: latency and
    // throughput of all its requests (`Network.emulateNetworkConditionsByRule`, one rule for
    // every URL), and the same in what the page reads of its connection
    // (`Network.overrideNetworkState`: `navigator.connection`, `navigator.onLine`). A Chromium
    // without the rules (an older browser server) gets the deprecated
    // `Network.emulateNetworkConditions` with the same numbers. Chromium keeps conditions per
    // page target (measured: users' pages in one browser are throttled apart), so a popup is not
    // throttled by its opener's: it is attached and gets them itself. Neither are the targets
    // Chromium runs apart from the page (service workers, shared workers, out-of-process
    // iframes): they get them as they start, through the page's auto-attach, as they get the
    // identity. The engine gives the setting as DevTools takes it (`__browserOptions().network`:
    // latency in ms, throughput in bytes per second, -1 for unlimited).
    //
    // The conditions are the user's: what its flow set with `vu.browserNetwork()`, else the
    // setting's. They reach every open page of every context the user made, and every page it
    // opens later; a new user starts from the setting again.
    //
    // Once bt set conditions on a page, Chromium leaves Playwright's `context.setOffline()` without
    // effect there (measured: a fetch still succeeds), so from then on bt sends the context's
    // offline state (its `offline` option, then what `setOffline` set: `offlines`) with its own.
    const offlines = new WeakMap();
    const UNTHROTTLED = {latency: 0, downloadThroughput: -1, uploadThroughput: -1};
    // Per browser: false when it does not know `emulateNetworkConditionsByRule`.
    const byRule = new Map();
    // The conditions in force for the user, or null for none.
    const networkOf = s => s.network !== undefined ? s.network : JSON.parse(__browserOptions()).network || null;
    // The calls that give a target the conditions and offline state of page `t`.
    const conditionCalls = (t, rules) => {
        const state = {offline: t.offline, ...(t.conditions || UNTHROTTLED)};
        if (!rules) return [["Network.emulateNetworkConditions", state]];
        const matched = t.conditions || t.offline ? [{urlPattern: "", ...state}] : [];
        return [["Network.emulateNetworkConditionsByRule", {offline: t.offline, matchedNetworkConditions: matched}],
            ["Network.overrideNetworkState", state]];
    };
    const conditionPage = async t => {
        if (byRule.get(t.key) !== false) {
            const [rule, state] = conditionCalls(t, true);
            try {
                await t.cdp.send(rule[0], rule[1]);
                // A Chromium with the rules but not the state override throttles all the same.
                await t.cdp.send(state[0], state[1]).catch(() => {});
                return;
            } catch (e) {
                if (!/wasn't found/.test(firstLine(e))) throw e;
                byRule.set(t.key, false);
            }
        }
        const [[method, params]] = conditionCalls(t, false);
        await t.cdp.send(method, params);
    };
    const conditionChild = (t, child) => {
        for (const [method, params] of conditionCalls(t, byRule.get(t.key) !== false)) child.send(method, params);
    };
    // Gives page `t`, and the targets reached through it, the user's conditions now. A page bt
    // never throttled keeps what Playwright gives it.
    const condition = async (s, t) => {
        const set = s.network;
        const conditions = networkOf(s);
        if (!conditions && !t.conditioned) return;
        t.conditioned = true;
        t.conditions = conditions;
        t.offline = !!offlines.get(t.context);
        await conditionPage(t);
        for (const child of t.children) conditionChild(t, child);
        // Its targets from now on, once it has the identity they are to get too.
        await t.identified;
        await (t.attaching || (t.attaching = autoAttach(t, t.cdp)));
        // `vu.browserNetwork()` changed them meanwhile: a popup still being attached is not
        // among the context's pages it reached, so it gets them here.
        if (s.network !== set && !t.page.isClosed()) await condition(s, t);
    };
    // Every open page of the user gets the conditions in force now.
    const throttle = async s => {
        const throttled = networkOf(s) !== null;
        const pages = [];
        for (const context of s.contexts) pages.push(...context.pages());
        await Promise.all(pages.map(async page => {
            // One still being attached gets them there.
            await s.pages.get(page);
            if (page.isClosed()) return;
            let t = s.targets.get(page);
            if (!t) {
                if (!throttled) return;
                let cdp = s.cdps.get(page);
                if (!cdp) s.cdps.set(page, cdp = await own(() => page.context().newCDPSession(page)));
                t = targetOf(s, page, cdp);
            }
            try { await condition(s, t); } catch (e) { if (!page.isClosed()) throw e; }
        }));
    };
    // Playwright's offline state of `context`: bt sends it with its own conditions to the pages
    // it throttled.
    const watchOffline = (s, context) => {
        const setOffline = context.setOffline;
        context.setOffline = async function (offline, ...rest) {
            await setOffline.call(this, offline, ...rest);
            offlines.set(context, !!offline);
            const throttled = [...s.targets.values()].filter(t => t.context === context && t.conditioned && !t.page.isClosed());
            await Promise.all(throttled.map(t => condition(s, t)));
        };
    };

    // ---- block and ignore ----
    // The flow's patterns, compiled by the engine (`__browserOptions().filter`), with their
    // regular expressions made here once per page.
    const filterOf = s => {
        const raw = JSON.parse(__browserOptions()).filter;
        if (!raw) return undefined;
        const compile = list => list.map(f => ({...f, regex: new RegExp(f.regex)}));
        return s.filter = {block: compile(raw.block), ignore: compile(raw.ignore)};
    };
    // Blocking on a page's session, in place before `newPage` returns. Chromium blocks by
    // itself what `Network.setBlockedURLs` takes (host patterns, without a round trip), but
    // only subresources and only with the Network domain on. Everything else, documents among
    // them (pages and frames), is paused by `Fetch.enable` patterns that match at least what
    // the pattern does and checked here exactly: blocked (`BlockedByClient`) or let through.
    // `network`: the Network domain is on (`capture`). Chromium blocks a redirect's target as
    // the request it is.
    const filtering = async (s, cdp, filter, network) => {
        const block = filter && filter.block;
        if (!block || !block.length) return;
        const native = network ? block.filter(f => f.chromium) : [];
        const patterns = [];
        for (const f of block) {
            const documentOnly = native.includes(f);
            for (const urlPattern of f.fetch) patterns.push(documentOnly
                ? {urlPattern, resourceType: "Document", requestStage: "Request"}
                : {urlPattern, requestStage: "Request"});
        }
        cdp.on("Fetch.requestPaused", e => {
            const pattern = capture.matching(block, e.request.url), blocked = pattern !== undefined;
            // For the message of a navigation that fails with it (a redirect's target).
            if (blocked && e.resourceType === "Document") s.blockedDocument = pattern;
            const call = blocked
                ? cdp.send("Fetch.failRequest", {requestId: e.requestId, errorReason: "BlockedByClient"})
                : cdp.send("Fetch.continueRequest", {requestId: e.requestId});
            // A page that closed meanwhile has no request to go on with.
            call.catch(() => {});
        });
        const calls = [cdp.send("Fetch.enable", {patterns})];
        if (native.length) calls.push(cdp.send("Network.setBlockedURLs", {urlPatterns: native.map(f => ({urlPattern: f.chromium, block: true}))}));
        await Promise.all(calls);
    };
    // A validation counts what was blocked and ignored per pattern, under the transaction the
    // request started in, or the scope's when it started in none.
    const tally = (s, start, pattern, how) => {
        if (!start || start.root !== s.vu.__scope) return;
        let f = start.frame;
        while (f && !f.own) f = f.parent;
        const counts = f && !f.closed ? f.filtered || (f.filtered = new Map())
            : s.unowned && s.unowned.root === start.root ? s.unowned.counts
            : (s.unowned = {root: start.root, counts: new Map()}).counts;
        let c = counts.get(pattern);
        if (!c) {
            // Listed as the settings list them: block patterns, then ignore patterns.
            const all = s.filter ? [...s.filter.block, ...s.filter.ignore] : [];
            counts.set(pattern, c = {pattern, blocked: 0, ignored: 0, order: all.findIndex(f => f.pattern === pattern)});
        }
        c[how]++;
    };
    const tallied = counts => [...counts.values()].sort((a, b) => a.order - b.order)
        .map(({pattern, blocked, ignored}) => ({pattern, blocked, ignored}));

    // A validation shows DOMContentLoaded and load of each main document on the waterfall
    // of the transaction the document started in, on Chromium's clock moved to its wall clock.
    const MARKS = {"Page.domContentEventFired": "domContentLoaded", "Page.loadEventFired": "load"};
    const marks = async (s, ps) => {
        for (const [event, name] of Object.entries(MARKS)) ps.cdp.on(event, params => {
            const d = ps.document;
            if (!d || !d.frame || d.frame.tx < 0 || d.root !== s.vu.__scope || ps.wall === undefined) return;
            try { __browserMark(d.frame.tx, name, (params.timestamp + ps.wall) * 1000); }
            catch (e) { log.error("browser: " + event + ": " + (e && e.stack || e)); }
        });
        await ps.cdp.send("Page.enable");
    };

    // ---- the browser's console, in a validation ----
    // What the page logs (`console.*`), its uncaught errors, and what Chromium logs about it
    // (`Log.entryAdded`: a CORS refusal's explanation, "Failed to load resource"), each as a
    // validation event of the transaction open when it came (`__browserConsole`). A message is
    // cut at CONSOLE_TEXT characters; a transaction (or what runs outside any in a scope) shows
    // its first CONSOLE_PER_TX, then says how many more there were.
    const CONSOLE_TEXT = 2000, CONSOLE_PER_TX = 200;
    const LEVELS = {error: "error", assert: "error", warning: "warning", debug: "debug", verbose: "debug", trace: "debug"};
    // An argument as the DevTools console shows it in one line: an object by its preview.
    const previewText = p => {
        const parts = (p.properties || []).map(q => p.subtype === "array" ? q.value : `${q.name}: ${q.type === "string" ? JSON.stringify(q.value) : q.value}`);
        if (p.overflow) parts.push("…");
        return p.subtype === "array" ? `[${parts.join(", ")}]` : `${p.description && p.description !== "Object" ? p.description + " " : ""}{${parts.join(", ")}}`;
    };
    const argText = a => a.type === "string" ? a.value
        : a.value !== undefined ? JSON.stringify(a.value)
        : a.preview && a.subtype !== "error" ? previewText(a.preview) : a.unserializableValue || a.description || a.type;
    const lineOf = n => typeof n === "number" && n >= 0 ? n + 1 : undefined;
    const consoleOf = async (s, ps) => {
        const on = (event, entry) => ps.cdp.on(event, params => {
            try { consoleEntry(s, entry(params)); } catch (e) { log.error("browser: " + event + ": " + (e && e.stack || e)); }
        });
        on("Runtime.consoleAPICalled", e => {
            const top = e.stackTrace && e.stackTrace.callFrames && e.stackTrace.callFrames[0];
            return {level: LEVELS[e.type] || "info", source: "console", text: (e.args || []).map(argText).join(" "),
                url: top && top.url, line: top && lineOf(top.lineNumber), epochMs: e.timestamp};
        });
        on("Runtime.exceptionThrown", e => {
            const d = e.exceptionDetails || {};
            return {level: "error", source: "exception", text: d.exception && d.exception.description || d.text,
                url: d.url, line: lineOf(d.lineNumber), epochMs: e.timestamp};
        });
        on("Log.entryAdded", ({entry}) => ({level: LEVELS[entry.level] || "info", source: entry.source,
            text: entry.text, url: entry.url, line: lineOf(entry.lineNumber), epochMs: entry.timestamp}));
        await Promise.all([ps.cdp.send("Runtime.enable"), ps.cdp.send("Log.enable")]);
    };
    // The transaction an entry counts toward: the own frame of what is open, or the scope's.
    const consoleHolder = (s, frame) => {
        let f = frame;
        while (f && !f.own) f = f.parent;
        if (f && !f.closed) return f;
        const root = s.vu.__scope;
        if (!s.unownedConsole || s.unownedConsole.root !== root) s.unownedConsole = {root, tx: -1, consoleCount: 0, consoleDropped: 0};
        return s.unownedConsole;
    };
    const consoleEntry = (s, entry) => {
        // What the previous user's page logs while it is reset is no one's.
        if (s.resetting) return;
        // Chromium also logs failed resources. A URL-only allowance covers every network
        // error at the URLs it matches, even when the log entry has no method or request id.
        if (entry.source === "network" && entry.level === "error" &&
            browserErrorRulesFor(s.vu.vars, entry.url)?.some(rule => rule.method === undefined && rule.value === undefined)) return;
        const frame = owner(s), holder = consoleHolder(s, frame);
        holder.consoleCount = (holder.consoleCount || 0) + 1;
        if (holder.consoleCount > CONSOLE_PER_TX) { holder.consoleDropped = (holder.consoleDropped || 0) + 1; return; }
        const text = String(entry.text == null ? "" : entry.text);
        entry.text = text.length > CONSOLE_TEXT ? text.slice(0, CONSOLE_TEXT) + `… (${text.length} characters)` : text;
        if (typeof entry.url === "string" && entry.url.length > 1000) entry.url = entry.url.slice(0, 1000);
        if (!(entry.epochMs > 0)) entry.epochMs = Date.now();
        __browserConsole(frame ? frame.tx : -1, JSON.stringify(entry));
    };
    // What was left out of a transaction's (or a scope's) console, as one more entry.
    const consoleDropped = (holder, tx) => {
        if (!holder || !holder.consoleDropped) return;
        const n = holder.consoleDropped;
        holder.consoleDropped = 0;
        try {
            __browserConsole(tx, JSON.stringify({level: "warning", source: "bt", epochMs: Date.now(),
                text: `${n} more console ${n === 1 ? "message" : "messages"} not shown: a validation shows the first ${CONSOLE_PER_TX} of each transaction`}));
        } catch (e) { log.warn("browser: " + firstLine(e)); }
    };

    // ---- page stats, in a validation ----
    // `browser-stats.js` turns the pages' readings into numbers. Each transaction that used the
    // browser shows, as it ends, what the main thread of the user's measured pages did while it
    // ran and the state of each page then (`__browserStats`); each long animation frame that
    // blocked shows as it arrives, in the innermost transaction open when the frame started
    // (`__browserLongFrame`). A reading (`Performance.getMetrics`) is taken when an own frame
    // opens (not awaited: it is sent ahead of what the body does next), at each main-frame
    // document request and commit (`browser-stats.js` says why), and as the transaction ends,
    // after its end is taken, at most STATS_TIMEOUT. A run takes none of them and installs
    // nothing: `statsPages` stays empty.
    const STATS_TIMEOUT = 1000;
    // A scope shows at most LONG_FRAMES long frames. One arrives after its frame was
    // presented: a transaction that ended up to LONG_FRAME_LATE ms before still gets it.
    const LONG_FRAMES = 500, LONG_FRAME_LATE = 2000;
    // How long a flow's end waits for the long frames of its last transaction.
    const LONG_FRAME_SETTLE = 300;
    // The baseline of a page opened since a transaction started: its totals from zero.
    const OPENED_SINCE = freeze({total: undefined});
    // A call bt makes for itself, in no transaction: none counts as having used the browser.
    const quietly = (s, call) => {
        const previous = flowContextGet();
        if (previous && previous.root) flowContextSet({vu: s.vu, root: previous.root, tx: -1, hook: false});
        try { return Promise.resolve(call()); } catch (e) { return Promise.reject(e); }
        finally { flowContextSet(previous); }
    };
    // A reading of page `ps` added to its totals, as they are after it (`browser-stats.js`'s
    // `feed`); undefined when the call failed. Replies come in the order of the calls, and each
    // is added in the same step, so the totals follow the page's order.
    const statsRead = (s, ps) => quietly(s, () => ps.cdp.send("Performance.getMetrics"))
        .then(reply => ps.stats ? stats.feed(ps.stats, reply) : undefined, () => undefined);
    const statsOf = async (s, ps, page) => {
        ps.stats = stats.page();
        // The new document's first reading: near zero when its process is new. Its Page events
        // are on for the marks.
        ps.cdp.on("Page.frameNavigated", e => {
            const frame = e && e.frame;
            if (frame && !frame.parentId && frame.id === ps.page.mainFrame) statsRead(s, ps);
        });
        ps.cdp.on("Runtime.bindingCalled", e => {
            try { longFrame(s, ps, e); } catch (error) { log.error("browser: Runtime.bindingCalled: " + (error && error.stack || error)); }
        });
        s.statsPages.add(ps);
        // Transactions open now started before anything this page did.
        for (const f of s.frames) if (f.own && f.statsOpen === undefined) { f.statsOpen = -Infinity; s.statsFrames.push(f); }
        // Its own binding and world: the INP script's, when it runs too, are not touched. The
        // Runtime domain is on for the console.
        const calls = [
            ps.cdp.send("Performance.enable"),
            ps.cdp.send("Runtime.addBinding", {name: stats.BINDING, executionContextName: stats.WORLD}),
            ps.cdp.send("Page.addScriptToEvaluateOnNewDocument", {source: stats.SCRIPT, worldName: stats.WORLD, runImmediately: true}),
        ];
        // Page stats never keep a page from being recorded.
        await Promise.all(calls.map(call => call.catch(e => log.warn("browser: a page's stats are incomplete: " + firstLine(e)))));
    };
    // An own frame opens: when it did, for long frames, and each measured page's totals now.
    const statsOpen = (s, f) => {
        const now = Date.now(), root = s.vu.__scope;
        f.statsOpen = now;
        let kept = s.statsFrames.filter(g => g.root === root && !(g.statsClose < now - LONG_FRAME_LATE));
        if (kept.length > 1000) kept = kept.filter(g => !g.closed);
        s.statsFrames = kept;
        kept.push(f);
        // While the session is reset for a new user the pages' totals are rebased: the
        // transaction counts from there.
        if (s.resetting) return;
        f.statsStart = new Map();
        for (const ps of s.statsPages) f.statsStart.set(ps, statsRead(s, ps));
    };
    // Transaction frame `f` ended (its end is taken): each measured page read again, with its
    // element count, then what they did since it started and their state now.
    const statsClose = (s, f) => {
        const start = f.statsStart, scope = f.root, pages = [...s.statsPages];
        f.statsStart = undefined;
        const each = pages.map(ps => Promise.all([
            statsRead(s, ps),
            quietly(s, () => ps.cdp.send("Runtime.evaluate", {expression: stats.ELEMENTS, returnByValue: true})).then(
                reply => reply && reply.result && typeof reply.result.value === "number" ? reply.result.value : undefined,
                () => undefined),
            start && start.has(ps) ? start.get(ps) : OPENED_SINCE,
        ]));
        let read;
        try { read = withTimeout(Promise.all(each), STATS_TIMEOUT, "page stats"); } catch (e) { read = Promise.reject(e); }
        return read.then(results => {
            const deltas = [], entries = [];
            results.forEach(([end, elements, began], i) => {
                if (!end) return;
                // A page whose reading at the start failed adds no work: it is not known.
                if (began) deltas.push(stats.delta(began.total, end.total));
                if (end.gauges) entries.push(stats.pageEntry(pathOf(urlOf(pages[i].tab)), end.gauges, elements));
            });
            // A scope that ended meanwhile has its transactions recorded already.
            if (!entries.length || scope !== s.vu.__scope) return;
            __browserStats(f.tx, JSON.stringify(stats.summary(deltas, entries)));
        }).catch(e => log.warn(`browser: no page stats of transaction ${f.name}: ${firstLine(e)}`));
    };
    // The innermost own transaction of this scope open when a long frame started at `at` (the
    // page's wall clock, which is bt's own when the browser runs on this machine), the latest
    // opened of several as deep.
    const startedIn = (s, at) => {
        const root = s.vu.__scope;
        let found;
        for (const f of s.statsFrames) {
            if (f.root !== root || !(f.statsOpen <= at) || f.statsClose <= at) continue;
            if (!found || f.depth > found.depth || f.depth === found.depth && f.statsOpen >= found.statsOpen) found = f;
        }
        return found;
    };
    const longFrame = (s, ps, e) => {
        // The INP script's calls, and what the previous user's page did while it is reset.
        if (!e || e.name !== stats.BINDING || s.resetting) return;
        const r = stats.longFrame(e.payload);
        if (!r) return;
        const root = s.vu.__scope;
        if (!s.longFrames || s.longFrames.root !== root) s.longFrames = {root, count: 0};
        const n = ++s.longFrames.count;
        if (n > LONG_FRAMES) {
            if (n === LONG_FRAMES + 1) log.warn(`browser: more than ${LONG_FRAMES} long animation frames in this iteration; the rest are not shown`);
            return;
        }
        const f = startedIn(s, r.epochMs);
        const {url, ...rest} = r;
        // The page's document then, as the page reported it.
        const record = {page: pathOf(url || urlOf(ps.tab)), ...rest};
        try { __browserLongFrame(f ? f.tx : -1, JSON.stringify(record)); }
        catch (error) { log.warn("browser: a long animation frame is not shown: " + firstLine(error)); }
    };

    // ---- page metrics: FCP, LCP, CLS, INP, DOMContentLoaded and Load of each page load ----
    // `browser-metrics.js` turns the page's events into metrics. A page load's metrics belong
    // to what was open on the main branch when its navigation started (as its document's
    // request does), also when they arrive after it ended; an INP to what was open when its
    // interactions started. They reach the engine (`__browserMetrics`), which records them as
    // custom samples named after that transaction, or outside any after the page's path
    // (`page`): FCP, DOMContentLoaded and Load as they come, LCP, CLS and INP when the load is
    // finalised (`browser-metrics.js`), at the latest when the iteration ends (`finish`, which
    // the engine calls also when it stops the user).
    const PATH = /^[a-z][a-z0-9+.-]*:\/\/[^\/?#]*([^?#]*)/i;
    const pathOf = url => { const m = PATH.exec(url || ""); return m ? m[1] || "/" : String(url || ""); };
    // What a page load or interaction during a reset belongs to: no flow scope.
    const NO_ONE = freeze({root: undefined, tx: -1, attempt: undefined, name: undefined});
    const outside = s => {
        const root = s.vu.__scope;
        if (!s.outside || s.outside.root !== root) s.outside = {root, tx: -1, attempt: undefined, name: undefined};
        return s.outside;
    };
    // Only what the selected metrics need is switched on, by mechanism: lifecycle events give
    // FCP, DOMContentLoaded and Load together; the performance timeline LCP and CLS, one entry
    // type each; the interaction script INP. A run records the selected metrics; a validation
    // also shows what a mechanism that is on gives for nothing (all three lifecycle times).
    const measure = async (s, ps, selected) => {
        const lifecycle = selected.some(m => LIFECYCLE_METRICS.includes(m));
        const types = [selected.includes("LCP") && "largest-contentful-paint", selected.includes("CLS") && "layout-shift"].filter(Boolean);
        ps.shown = new Set(ps.inspect && lifecycle ? [...selected, ...LIFECYCLE_METRICS] : selected);
        ps.metrics = metrics.page(ps.page.mainFrame);
        // While the session is reset for a new user, its page loads are no one's.
        ps.metrics.owner = () => s.resetting ? NO_ONE : owner(s) || outside(s);
        ps.metrics.waits = LIFECYCLE_METRICS.filter(m => ps.shown.has(m));
        for (const event of metrics.EVENTS) ps.cdp.on(event, params => {
            try { onMetric(s, ps, event, params); } catch (e) { log.error("browser: " + event + ": " + (e && e.stack || e)); }
        });
        s.metricPages.add(ps);
        const calls = [];
        // Every metric needs frameNavigated. In a validation marks and consoleOf
        // have already enabled Page and Runtime on this same CDP session.
        if (!ps.inspect) calls.push(ps.cdp.send("Page.enable"));
        if (lifecycle) calls.push(ps.cdp.send("Page.setLifecycleEventsEnabled", {enabled: true}));
        if (types.length) calls.push(ps.cdp.send("PerformanceTimeline.enable", {eventTypes: types}));
        if (selected.includes("INP")) {
            if (!ps.inspect) calls.push(ps.cdp.send("Runtime.enable"));
            calls.push(
                ps.cdp.send("Runtime.addBinding", {name: metrics.BINDING, executionContextName: metrics.WORLD}),
                ps.cdp.send("Page.addScriptToEvaluateOnNewDocument", {source: metrics.SCRIPT, worldName: metrics.WORLD, runImmediately: true}),
            );
        }
        await Promise.all(calls);
    };
    const onMetric = (s, ps, method, params) => {
        const out = [];
        metrics.feed(ps.metrics, method, params, out);
        // An interaction's announcement; page stats' calls of their own binding are none.
        if (method === "Runtime.bindingCalled" && params.name === metrics.BINDING && metrics.outstanding(ps.metrics)) s.announced = __browserNow();
        // A validation names the largest contentful element, while it is still there.
        if (method === "PerformanceTimeline.timelineEventAdded" && ps.inspect) describe(ps, params.event);
        if (out.length) send(s, ps, out);
    };
    const describe = (ps, e) => {
        const node = e && e.type === "largest-contentful-paint" && e.lcpDetails && e.lcpDetails.nodeId;
        const l = ps.metrics.current;
        if (!node || !l) return;
        ps.cdp.send("DOM.describeNode", {backendNodeId: node}).then(({node: n}) => {
            if (l.lcpNode !== node) return;
            const attrs = n.attributes || [];
            const attr = name => { const i = attrs.indexOf(name); return i >= 0 && i % 2 === 0 ? attrs[i + 1] : ""; };
            const id = attr("id"), cls = attr("class").trim().split(/\s+/)[0];
            l.lcpElement = String(n.localName || n.nodeName || "").toLowerCase() + (id ? "#" + id : cls ? "." + cls : "");
        }, () => {});
    };
    const finalise = (s, ps) => {
        const out = [];
        metrics.finalise(ps.metrics, out);
        if (out.length) send(s, ps, out);
    };
    const send = (s, ps, out) => {
        const records = [];
        for (const r of out) {
            if (!ps.shown.has(r.name)) continue;
            const f = r.tag !== undefined ? r.tag : r.load.owner;
            // A page load or interaction of an earlier iteration of the user was recorded then.
            if (!f || f.root !== s.vu.__scope) continue;
            records.push({
                name: r.name, value: r.value, unit: r.unit, tx: f.tx,
                retry: f.attempt ? f.attempt.id : -1, parent: f.name, page: pathOf(r.load.url),
                // A time from the navigation's start ends at its start plus the time.
                epochMs: r.unit === "ms" && r.name !== "INP" ? r.load.wall * 1000 + r.value : undefined,
                url: r.name === "LCP" ? r.url : undefined,
                element: r.name === "LCP" ? r.load.lcpElement : undefined,
            });
        }
        if (!records.length) return;
        try { __browserMetrics(JSON.stringify(records)); }
        catch (e) { log.warn("browser: page metrics not recorded: " + firstLine(e)); }
    };
    // The iteration ends: every measured page's current load is final.
    const finishMetrics = vu => {
        const s = sessions.get(vu);
        if (!s) return;
        for (const ps of s.metricPages) finalise(s, ps);
    };
    // How long the flow's end waits for a selected FCP, DOMContentLoaded or Load of a committed
    // page load still to come (Playwright's own `load` can come before this session's), and how long
    // after an interaction started a transaction's end (or the flow's) waits for its entry:
    // Chromium reports it after the next paint, and never for one shorter than 16 ms. The
    // wait is no part of the transaction's time; without it, an interaction the flow follows
    // with a navigation at once is lost with its page.
    const METRICS_WAIT = 500, INTERACTION_WAIT = 150;
    // Whether something is still to come: a lifecycle metric of a committed page load (unless
    // `load` is false), or an interaction's entry for INTERACTION_WAIT after it started.
    const pendingMetrics = (s, load = true) => {
        const recent = s.announced !== undefined && __browserNow() < s.announced + INTERACTION_WAIT;
        for (const ps of s.metricPages) {
            const what = metrics.outstanding(ps.metrics);
            if (what === "load" ? load : what === "interaction" && recent) return true;
        }
        return false;
    };
    const settleMetrics = (s, ms, load) => new Promise(resolve => {
        const until = __browserNow() + ms;
        const poll = () => {
            if (!pendingMetrics(s, load) || __browserNow() >= until) return resolve();
            try { timers.setTimeout(poll, 10); } catch (_) { resolve(); }
        };
        poll();
    });
    // A transaction that ends with an interaction's entry still to come.
    const interacting = s => s.metricPages.size && pendingMetrics(s, false);

    // Every context the user makes, its own from `vu.page()` and those from
    // `vu.browser().newContext()`, has its pages attached: for identity, capture, blocking or
    // throttling, which `vu.browserNetwork()` may turn on later.
    // `identity`: its pages identify as the regular Chrome the browser is.
    const watch = (s, context, identity) => {
        if (identity) identifyRequests(s, context);
        s.contexts.add(context);
        context.once("close", () => s.contexts.delete(context));
        watchOffline(s, context);
        // A page the page opened itself (a popup) reaches the flow (`page` and `popup` events,
        // `context.pages()`) once it is attached, so what the flow does with it has its identity,
        // capture and blocking; what it did before that is not covered.
        const onPage = context._onPage;
        if (typeof onPage === "function") {
            context._onPage = function (page) {
                attach(s, page, identity).then(() => { if (!page.isClosed()) onPage.call(this, page); });
            };
        } else {
            context.on("page", page => { attach(s, page, identity); });
        }
        const newPage = context.newPage;
        context.newPage = async function (...args) {
            const made = await newPage.apply(this, args);
            await attach(s, made, identity);
            return made;
        };
    };
    const instrument = (s, browser) => {
        const newContext = browser.newContext;
        // Unwrapped, for the identity probe's own context.
        s.newContext = newContext;
        browser.newContext = async function (...args) {
            // A context of the flow's own (`browser.newPage()` makes one too) goes with the
            // user's session.
            if (!internal) taint(s, "browser.newContext");
            const made = await newContext.apply(this, args);
            const options = args[0];
            offlines.set(made, !!(options && options.offline));
            // The setting in force, unless the context has a user agent of its own.
            watch(s, made, JSON.parse(__browserOptions()).identity === true && !(options && options.userAgent));
            return made;
        };
    };
    // Busy renderers can keep several discarded documents. In low-memory mode, spread
    // the cost of a full collection over multiple navigations. A slow or closing page
    // must not hold up the next iteration indefinitely or turn a pass into a failure.
    const GC_NAVIGATIONS = 3, GC_TIMEOUT = 1000;
    // The flow's end waits for body fetches still under way, at most BODY_TIMEOUT, so their
    // samples are recorded in the scope they ran in; before that, at most METRICS_WAIT for a
    // page load's lifecycle metrics or an interaction's entry still to come. A validation's
    // long frames come after their frame was presented: the last transaction's are waited
    // for first (`browser-stats.js`'s FLUSH), at most LONG_FRAME_SETTLE.
    const settle = (vu, run, iteration) => {
        const s = sessions.get(vu);
        if (!s) return run;
        const wait = async () => {
            if (s.statsPages.size && !s.resetting) await Promise.all([...s.statsPages].map(ps =>
                withTimeout(quietly(s, () => ps.cdp.send("Runtime.evaluate", {expression: stats.FLUSH, awaitPromise: true})), LONG_FRAME_SETTLE, "long frames")
                    .catch(() => {})));
            if (s.metricPages.size && pendingMetrics(s)) await settleMetrics(s, METRICS_WAIT, true);
            if (s.fetching.size) { await Promise.allSettled([...s.fetching]); flush(s); }
            if ([...s.captures].some(ps => ps.film)) await settleFilm(s);
            // Only between iterations, after any transaction and its page measurements.
            if (iteration && s.navigations >= GC_NAVIGATIONS && s.page && !s.crashed && !s.page.isClosed()) {
                s.navigations = 0;
                await withTimeout(quietly(s, () => s.page.requestGC()), GC_TIMEOUT, "page collection").catch(() => {});
            }
        };
        return run.then(async value => { await wait(); return value; }, async error => { await wait(); throw error; });
    };

    // ---- what a transaction that used the browser reports as it ends ----
    // One error per failure: the transaction whose body threw it reports it; one that passes
    // on an error a nested transaction reported reports none. With the error (when a sink stores it), and in a validation run for every such
    // transaction, a screenshot of the user's page, taken after the transaction's end.
    const SHOT_TIMEOUT = 5000, CDP_SHOT_TIMEOUT = 1500;
    // Keep at most one validation image per page in this flow scope. A page
    // can be handed to another user, so page identity alone is insufficient.
    const previousShots = new WeakMap();
    const takeShot = async (s, page, scope, options, timeout, record) => {
        const {type, quality, show} = options;
        const previous = previousShots.get(scope)?.get(page);
        let image, source = "playwright";
        try {
            const bytes = await withTimeout(page.screenshot({type, quality, timeout}), timeout + 250, "screenshot");
            image = bytes.toString("base64");
            if (!image) throw new Error("empty screenshot");
        } catch (e) {
            const failure = firstLine(e);
            try {
                const cdp = s.cdps.get(page);
                if (!cdp) throw new Error("no DevTools session");
                const params = {format: type, quality, captureBeyondViewport: false};
                const result = await withTimeout(cdp.send("Page.captureScreenshot", params), CDP_SHOT_TIMEOUT, "DevTools screenshot");
                if (!result.data) throw new Error("empty DevTools screenshot");
                image = result.data;
                source = "cdp";
            } catch (retry) {
                const reason = failure + "; " + firstLine(retry);
                log.warn("browser: no screenshot of the page: " + reason);
                // Only a validation shows why: a run's errors are grouped by their message.
                if (!show || !record.message) return;
                if (previous) {
                    Object.assign(record, previous, {source: "previous"});
                    record.message += "\nScreenshot from previous transaction (" + new Date(record.capturedAt).toISOString() + "). Current capture failed: " + reason;
                } else {
                    record.message += "\nScreenshot unavailable: " + reason;
                }
                return;
            }
        }
        const shot = {image, mimeType: "image/" + type, show: !!show, source, capturedAt: Date.now()};
        Object.assign(record, shot);
        // The validation event omits bytes above 1 MiB.
        if (show && image.length <= 4 * Math.ceil(1024 * 1024 / 3)) {
            if (!previousShots.has(scope)) previousShots.set(scope, new WeakMap());
            previousShots.get(scope).set(page, shot);
        }
    };
    // A failed transaction's page title and text, in a validation: each call's limit, and how
    // many characters of the text.
    const PAGE_TIMEOUT = 1000, PAGE_TEXT = 2000;
    // Whether `error` is reported for the first time in this scope; it is from now on.
    const claim = (s, error) => {
        const r = s.reported || (s.reported = {objects: new WeakSet(), values: new Set()});
        const set = error !== null && (typeof error === "object" || typeof error === "function") ? r.objects : r.values;
        if (set.has(error)) return false;
        set.add(error);
        return true;
    };
    // The user's own page when it is open, else the most recently opened open page of its
    // context, then of the contexts it made itself, newest first.
    const userPage = s => {
        if (s.page && !s.page.isClosed()) return s.page;
        const contexts = s.browser ? s.browser.contexts().filter(c => c !== s.context).reverse() : [];
        if (s.context) contexts.unshift(s.context);
        for (const context of contexts) {
            const pages = context.pages();
            for (let i = pages.length - 1; i >= 0; i--) if (!pages[i].isClosed()) return pages[i];
        }
        return undefined;
    };
    const urlOf = page => { try { return page.url(); } catch (_) { return ""; } };
    // What transaction frame `f` reports: its error when it failed of its own, and the
    // screenshot the engine asks for (`__browserShots`). Undefined when there is nothing.
    const finish = (s, f, failed, error, timeout) => {
        f.reported = true;
        let message;
        if (failed && claim(s, error)) message = plain(error instanceof Error ? error.message : error);
        const shot = __browserShots(message !== undefined);
        if (message === undefined && shot === undefined && !f.filtered) return undefined;
        const scope = f.root;
        return (async () => {
            const record = {};
            if (f.filtered) record.filtered = tallied(f.filtered);
            const page = userPage(s);
            if (message !== undefined) {
                record.message = message;
                record.url = page ? urlOf(page) : "";
            }
            if (shot !== undefined && !page && message !== undefined && JSON.parse(shot).show) {
                record.message += "\nScreenshot unavailable: no open page";
            }
            if (shot !== undefined && page) {
                const options = JSON.parse(shot);
                await takeShot(s, page, scope, options, timeout, record);
                // A validation shows what the failed step left on screen: the page's title and
                // the start of its visible text (a login, error or firewall page says so).
                if (message !== undefined && options.show) {
                    try { record.title = await withTimeout(page.title(), PAGE_TIMEOUT, "title"); } catch (_) {}
                    try {
                        record.text = await withTimeout(page.evaluate(max => (document.body ? document.body.innerText : "").replace(/\n{3,}/g, "\n\n").slice(0, max), PAGE_TEXT), PAGE_TIMEOUT, "page text");
                    } catch (_) {}
                }
            }
            // A scope that ended meanwhile has its transactions recorded already.
            if (scope === s.vu.__scope) __browserTxEnd(f.tx, JSON.stringify(record));
        })().catch(e => log.warn("browser: " + firstLine(e)));
    };
    // ---- the session's browser, context and page ----
    // A browser call in a transaction: it and the transactions around it used the browser.
    const used = c => { for (let f = c.frame; f && !f.used; f = f.parent) f.used = true; };
    // One promise per thing being made, so parallel branches asking at once share it.
    const once = (s, key, make) => s.pending[key] || (s.pending[key] = make().finally(() => { s.pending[key] = undefined; }));
    const usable = s => { if (s.closed !== undefined) throw new Error(s.closed); };

    // ---- handing the session to the next new user ----
    // bt's own calls of what taints a session.
    let internal = 0;
    const own = call => { internal++; try { return call(); } finally { internal--; } };
    // The flow did something to the context or its page that the reset does not undo: the
    // session goes with the user.
    const taint = (s, what) => { if (s.tainted === undefined) s.tainted = what; };
    // What persists in a context or on a page past the reset, by object, for `taintOn`.
    const CONTEXT_TAINTS = ["addInitScript", "exposeBinding", "exposeFunction", "grantPermissions", "route", "routeFromHAR",
        "routeWebSocket", "setExtraHTTPHeaders", "setGeolocation", "setHTTPCredentials", "setOffline", "newCDPSession"];
    const PAGE_TAINTS = ["addInitScript", "addLocatorHandler", "exposeBinding", "exposeFunction", "route", "routeFromHAR",
        "routeWebSocket", "setExtraHTTPHeaders", "setViewportSize", "emulateMedia", "pickLocator"];
    const BROWSER_TAINTS = ["newBrowserCDPSession", "startTracing", "bind", "_newContextForReuse"];
    const taintOn = (s, target, names, what) => {
        if (!target) return;
        for (const name of names) {
            const original = target[name];
            if (typeof original !== "function") continue;
            target[name] = function (...args) {
                if (!internal) taint(s, `${what}.${name}`);
                return original.apply(this, args);
            };
        }
    };
    // Every method of `target`'s class but `except` taints.
    const taintAll = (s, target, what, except = []) => {
        if (!target) return;
        const names = Object.getOwnPropertyNames(Object.getPrototypeOf(target))
            .filter(n => n !== "constructor" && !except.includes(n) && (!n.startsWith("_") || n === "_enable"));
        taintOn(s, target, names, what);
    };
    const watchContext = (s, context) => {
        taintOn(s, context, CONTEXT_TAINTS, "context");
        // Virtual authenticator credentials stay with the context.
        const setStorageState = context.setStorageState;
        context.setStorageState = function (state, ...rest) {
            if (state && typeof state === "object" && Array.isArray(state.credentials) && state.credentials.length) taint(s, "context.setStorageState");
            return setStorageState.call(this, state, ...rest);
        };
        taintOn(s, context.clock, ["install", "fastForward", "pauseAt", "resume", "runFor", "setFixedTime", "setSystemTime"], "clock");
        taintOn(s, context.credentials, ["install", "create", "delete"], "credentials");
        taintOn(s, context.tracing, ["start", "startChunk", "startHar", "group"], "tracing");
        taintAll(s, context.debugger, "debugger", ["pausedDetails"]);
        taintOn(s, context.request, ["dispose"], "request");
        // The origins whose storage the reset clears: of every frame of the context's pages.
        context.on("framenavigated", frame => visited(s, frame.url()));
        context.on("page", page => { for (const frame of page.frames()) visited(s, frame.url()); });
    };
    const watchPage = (s, page) => {
        taintOn(s, page, PAGE_TAINTS, "page");
        taintAll(s, page.coverage, "coverage");
        taintAll(s, page.screencast, "screencast", ["stop", "hideActions", "hideOverlays"]);
        // A history or fragment change fires framenavigated without discarding a
        // document. Count main page loads only, using Playwright's existing events.
        if (s.navigations !== undefined) page.on("domcontentloaded", () => {
            if (!s.resetting && s.page === page) s.navigations++;
        });
        page.once("crash", () => { if (s.page === page) s.crashed = true; });
        for (const frame of page.frames()) visited(s, frame.url());
    };
    const ORIGIN = /^(https?):\/\/(?:[^\/?#@]*@)?([^\/?#]+)/i;
    const visited = (s, url) => {
        const m = ORIGIN.exec(url || "");
        if (m) s.origins.add(m[1].toLowerCase() + "://" + m[2].toLowerCase());
    };
    // The listeners on `target` now are Playwright's own and bt's: a reset keeps them, and
    // removes those the flow added.
    const keepListeners = (s, target) => {
        const kept = new Set();
        // Even a target with no listener table yet may acquire flow listeners later.
        const events = target._events || {};
        for (const type of Object.keys(events)) {
            const list = events[type];
            for (const l of typeof list === "function" ? [list] : list) kept.add(l);
        }
        s.own.set(target, kept);
    };
    const dropListeners = s => {
        for (const [target, kept] of s.own) {
            const events = target._events || {};
            for (const type of Object.keys(events)) {
                const list = events[type];
                for (const l of typeof list === "function" ? [list] : [...list]) {
                    if (!kept.has(l)) target.removeListener(type, l.listener || l);
                }
            }
        }
    };
    // Calls that wait for an answer: what a session handed on may still have under way. bt's
    // DevTools calls (body fetches, blocking), listener changes and the identity probe's close
    // are no part of what the flow did.
    const settled = s => {
        for (const c of s.conn._callbacks.values()) {
            if (c.type !== "CDPSession" && c.method !== "updateSubscription" && !(c.type === "BrowserContext" && c.method === "close")) return false;
        }
        return true;
    };
    // Why `s` cannot be handed to a new user, or undefined when it can: its connection,
    // context and page are open, the page did not crash, the flow did nothing the reset cannot
    // undo, and nothing it started still waits for the browser.
    const unusable = s => {
        if (s.closed !== undefined || !s.conn || !s.browser) return "no open connection";
        if (!s.context || !s.page || s.page.isClosed()) return "no open context and page";
        if (s.crashed) return "the page crashed";
        if (s.tainted !== undefined) return `the flow called ${s.tainted}`;
        if (Object.values(s.pending).some(Boolean) || !settled(s)) return "a browser call is still under way";
        return undefined;
    };
    // The previous user's state is cleared from the context and its page, as a new context
    // would have it. Its other pages close; its page goes to about:blank with an empty
    // history; cookies, the HTTP cache and the storage of every origin its pages' frames
    // visited are cleared (local and session storage, IndexedDB, Cache Storage, service
    // workers); default timeouts and listeners the flow set are gone. What the page does
    // meanwhile is no one's (`resetting`).
    const reset = s => once(s, "reset", async () => {
        try {
            dropListeners(s);
            const options = JSON.parse(__browserOptions());
            const context = s.context, kept = s.page;
            context.setDefaultTimeout(options.timeout);
            context.setDefaultNavigationTimeout(options.navigationTimeout);
            kept.setDefaultTimeout(undefined);
            kept.setDefaultNavigationTimeout(undefined);
            await Promise.all(context.pages().filter(p => p !== kept).map(p => p.close()));
            await kept.goto("about:blank");
            let cdp = s.cdps.get(kept);
            if (!cdp) s.cdps.set(kept, cdp = await own(() => context.newCDPSession(kept)));
            const origins = [...s.origins];
            s.origins.clear();
            await Promise.all([
                context.clearCookies(),
                cdp.send("Network.clearBrowserCache"),
                cdp.send("Page.resetNavigationHistory"),
                ...origins.map(origin => cdp.send("Storage.clearDataForOrigin", {origin, storageTypes: "all"})),
            ]);
            // What the page had under way when it left is gone.
            for (const ps of s.captures) capture.clear(ps.page);
            // The setting's throttling, not what the user before set with `vu.browserNetwork()`.
            await throttle(s);
        } catch (e) {
            // A new context, as the user would have had without the hand-over.
            log.warn("browser: the previous user's browser context could not be reset; this user gets a new one: " + firstLine(e));
            const old = s.context;
            s.context = s.page = null;
            if (old) own(() => old.close()).catch(() => {});
        } finally {
            s.handover = s.resetting = false;
            // Where the new user's page stats count from.
            for (const ps of s.statsPages) statsRead(s, ps);
        }
    });
    const connect = s => s.browser ? Promise.resolve(s.browser) : once(s, "browser", async () => {
        await __browserConnect();
        // Its call logs come uncoloured (tools/playwright-client/shims/colors.js).
        const conn = client.createConnection();
        conn.onmessage = message => {
            const c = mainContext("the browser");
            if (c.vu !== s.vu) throw new Error("this browser belongs to another virtual user");
            __browserSend(JSON.stringify(message));
            used(c);
            arm(s, c);
        };
        s.conn = conn;
        const playwright = await conn.initializePlaywright();
        const browser = playwright._preLaunchedBrowser();
        if (!browser) throw new Error("the browser server has no browser; start it with chromium.launchServer()");
        instrument(s, browser);
        taintOn(s, browser, BROWSER_TAINTS, "browser");
        s.browser = browser;
        return browser;
    });
    const context = s => s.context ? Promise.resolve(s.context) : once(s, "context", async () => {
        const browser = await connect(s);
        const options = JSON.parse(__browserOptions());
        const made = await own(() => browser.newContext(options.context));
        if (options.lowMemory) s.navigations = 0;
        if (options.timeout !== undefined) made.setDefaultTimeout(options.timeout);
        if (options.navigationTimeout !== undefined) made.setDefaultNavigationTimeout(options.navigationTimeout);
        made.once("close", () => { if (s.context === made) { s.context = null; s.page = null; } });
        s.origins.clear();
        s.own = new Map();
        watchContext(s, made);
        keepListeners(s, made);
        keepListeners(s, browser);
        s.context = made;
        return made;
    });
    const page = s => s.page && !s.page.isClosed() ? Promise.resolve(s.page) : once(s, "page", async () => {
        const made = await (await context(s)).newPage();
        if (s.page) { s.own.delete(s.page); s.own.delete(s.page.mainFrame()); }
        s.page = made;
        if (s.navigations !== undefined) s.navigations = 0;
        s.crashed = false;
        watchPage(s, made);
        keepListeners(s, made);
        keepListeners(s, made.mainFrame());
        return made;
    });
    const entry = (what, get) => vu => {
        try {
            const c = flowContextGet();
            if (vu.__background || (c && c.vu && c.vu.__background)) throw background(`vu.${what}()`);
            const scope = flowScope(vu);
            const s = sessionOf(vu);
            usable(s);
            used(scope);
            // A session taken over is reset first: its listeners go before any message queued
            // for it is dispatched.
            const ready = s.handover ? reset(s) : undefined;
            // Messages queued while no scope was open are dispatched from here on.
            arm(s, scope);
            return ready ? ready.then(() => get(s)) : get(s);
        } catch (e) { return Promise.reject(e); }
    };
    __flowInstallBrowser(freeze({
        page: entry("page", page),
        browserContext: entry("browserContext", context),
        browser: entry("browser", connect),
        // The user's HTTP cookies (from `vu.get` and its relatives) into its browser context,
        // and back; each returns how many cookies it copied.
        cookiesToBrowser: entry("cookiesToBrowser", async s => {
            const made = await context(s);
            const cookies = JSON.parse(__cookie(3));
            if (cookies.length) await made.addCookies(cookies);
            return cookies.length;
        }),
        cookiesFromBrowser: entry("cookiesFromBrowser", async s => {
            const cookies = await (await context(s)).cookies();
            return __cookie(4, JSON.stringify(cookies));
        }),
        // The user's throttling from now on, read as the `browser.network` setting is: on every
        // page it has open and every page it opens later, across its iterations.
        browserNetwork(vu, network) {
            let conditions;
            try {
                if (network === undefined) throw new TypeError("vu.browserNetwork() takes a preset (none, 3g, slow4g, fast4g) or an object { latency, downloadKbps, uploadKbps }");
                conditions = JSON.parse(__browserNetwork(JSON.stringify(network)));
            } catch (e) { return Promise.reject(e); }
            return entry("browserNetwork", async s => { s.network = conditions; await throttle(s); })(vu);
        },
        close(vu) {
            const s = sessions.get(vu);
            if (!s) return;
            s.timers.clear();
            s.pumpRoot = null;
            s.waiting = false;
            // What the scope left open ends with it; a body still being fetched is not waited
            // for (its timeout was one of the timers), and a request still under way is
            // recorded, without a transaction, if it finishes in a later scope.
            if (s.unowned && s.unowned.counts.size) {
                const parts = tallied(s.unowned.counts).map(c => [c.blocked && `blocked ${c.blocked}`, c.ignored && `ignored ${c.ignored}`].filter(Boolean).join(", ") + ` (${c.pattern})`);
                log.info("browser: outside any transaction: " + parts.join("; "));
            }
            s.unowned = undefined;
            consoleDropped(s.unownedConsole, -1);
            s.unownedConsole = undefined;
            s.frames.clear();
            s.owners = [];
            s.fetching.clear();
            s.reported = undefined;
        },
        frameOpen: open,
        frameClose: close,
        settle,
        finish(vu) { finishMetrics(vu); finishFilm(vu); },
        // The user ended: its session for the next new user when it can be reset to a new
        // user's state, else undefined (the engine then closes its connection).
        release(vu) {
            const s = sessions.get(vu);
            if (!s) return undefined;
            sessions.delete(vu);
            const why = s.handover ? undefined : unusable(s);
            if (why !== undefined) {
                log.debug("browser: the next user gets a new browser context: " + why);
                return undefined;
            }
            return s;
        },
    }));
})();
