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
(() => {
    const sessions = new WeakMap();
    let nextTimer = 1;

    const sessionOf = vu => {
        let s = sessions.get(vu);
        if (!s) sessions.set(vu, s = {
            vu, conn: null, browser: null, context: null, page: null, closed: undefined,
            pending: Object.create(null), timers: new Map(), pumpRoot: null, waiting: false,
            // Request capture: open transactions and attempts, pages with a CDP session,
            // finished records not yet handed to the engine, body fetches under way.
            frames: new Set(), pages: new WeakMap(), out: [], fetching: new Set(), failedDocument: false,
            // Transaction ends: frames whose main document failed outside a retry attempt
            // since the last hand-over, the errors reported in this scope, and screenshots
            // under way after the error policy ended the scope.
            failedFrames: [], reported: undefined, holding: 0,
            // Page metrics: the pages measured, and per flow scope the frame of what runs
            // outside any transaction.
            // and when the last interaction whose entry is still to come started.
            metricPages: new Set(), outside: undefined, announced: undefined,
            // `block` and `ignore`: the filter of the pages attached last, and in a validation
            // what was blocked or ignored outside any transaction in this scope.
            filter: undefined, unowned: undefined, blockedDocument: undefined,
        });
        return s;
    };
    const background = what => new TypeError(`${what} is not available in vu.background: drive the browser from the flow, a vu.parallel branch, setup or teardown`);
    // Playwright's text as results and diagnostics carry it: without ANSI colour codes.
    const ANSI = /\u001b\[[0-9;?]*[ -\/]*[@-~]/g;
    const plain = value => String(value).replace(ANSI, "");
    const firstLine = e => plain(e && e.message || e).split("\n")[0];
    // The flow context the client runs in, which must be a user's main branch with its scope
    // open, or the screenshot taken as its error policy closed it (`shot`).
    const mainContext = what => {
        const c = flowContextGet();
        if (!c || !c.vu || !c.root || c.root.closed && !c.shot) throw __flowError("ScopeClosedError: " + what + " needs an active flow scope");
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
    // A closed scope stops the pump, unless a screenshot is being taken as it closed.
    const pumping = (s, root) => (!root.closed || s.holding > 0) && s.pumpRoot === root;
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
    // `__browserCapture()` flags.
    const CAPTURE = 1, INSPECT = 2, ERROR_DETAILS = 4, METRICS = 16, FILTER = 1024;
    // The page metrics, one flag each from METRICS on, in this order.
    const METRIC_NAMES = ["FCP", "LCP", "CLS", "INP", "DOMContentLoaded", "Load"];
    const LIFECYCLE_METRICS = ["FCP", "DOMContentLoaded", "Load"];
    const selectedMetrics = flags => METRIC_NAMES.filter((_, i) => flags & (METRICS << i));
    // How long a response body may take to arrive; past it the sample goes without.
    const BODY_TIMEOUT = 2000;

    const open = (c, tx, attempt, name) => {
        if (!c || !c.vu || c.vu.__background) return undefined;
        const s = sessionOf(c.vu);
        const parent = c.frame && !c.frame.closed ? c.frame : undefined;
        const f = {
            parent, root: c.root, depth: parent ? parent.depth + 1 : 1, children: 0, closed: false,
            // A transaction's own frame (not a retry attempt's); whether a browser call was
            // made in it or in a frame inside; its failed main document; what it reported.
            own: tx >= 0, used: false, docFailed: undefined, reported: false, shooting: undefined,
            tx: tx >= 0 ? tx : c.tx === undefined ? -1 : c.tx,
            name: name !== undefined ? name : parent ? parent.name : undefined,
            attempt: attempt || c.attempt, pending: null, session: s,
        };
        if (parent) parent.children++;
        s.frames.add(f);
        return f;
    };
    // Closes a frame: `failed` with `error` when its transaction's body threw. When bodies of
    // its requests are still being fetched, the transaction reports an error or a screenshot
    // (`finish`), or an interaction's entry is still to come, the transaction's end is taken
    // now (`__browserTxMark`) and the returned promise waits for them, bodies at most
    // BODY_TIMEOUT, the screenshot at most SHOT_TIMEOUT and the entry INTERACTION_WAIT: their
    // samples stay in the transaction and its attempt, and the wait does not count toward its
    // duration.
    const close = (f, tx, failed, error) => {
        if (f.closed) return undefined;
        f.closed = true;
        const s = f.session;
        s.frames.delete(f);
        if (f.parent) f.parent.children--;
        const bodies = f.pending && f.pending.size ? [...f.pending] : undefined;
        const report = f.own && !f.reported && (f.used || f.docFailed !== undefined);
        // What was blocked or ignored in a transaction that reports nothing else.
        if (f.filtered && !report && f.own && f.tx >= 0) {
            try { __browserTxEnd(f.tx, JSON.stringify({filtered: tallied(f.filtered)})); }
            catch (e) { log.error("browser: " + (e && e.stack || e)); }
        }
        // What it waits for starts now: the screenshot's call is only queued for the pump.
        const ending = report ? finish(s, f, failed, error, SHOT_TIMEOUT) : f.shooting;
        const entry = f.own && f.used && interacting(s);
        if (!bodies && !ending && !entry) return undefined;
        if (tx >= 0) __browserTxMark(tx);
        const waits = bodies ? [Promise.allSettled(bodies).then(() => flush(s))] : [];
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

    const flush = s => {
        if (!s.out.length) return;
        const root = s.vu.__scope;
        let closes;
        try { closes = __browserSamples(JSON.stringify(s.out), s.failedDocument); s.out = []; s.failedDocument = false; }
        catch (e) { if (s.out.length > 10000) s.out = []; return; }
        const failed = s.failedFrames;
        s.failedFrames = [];
        // A failed main document under a policy that ends the scope: the flow stops where it
        // is, as after a failed request; nothing is thrown into it. Its transaction reports
        // the failure now, while the page still shows it.
        if (closes && root) {
            for (const f of failed) if (!f.closed && !f.reported && f.root === root) hold(s, f);
            root.closed = true;
        }
    };
    const withTimeout = (promise, ms, what) => new Promise((resolve, reject) => {
        const timer = timers.setTimeout(() => reject(new Error(`no ${what} within ${ms} ms`)), ms);
        promise.then(value => { timers.clearTimeout(timer); resolve(value); }, error => { timers.clearTimeout(timer); reject(error); });
    });
    // A finished record, as the engine takes it, with what it belongs to.
    function emit(s, ps, r, flags) {
        const start = r.start;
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
        if (sample.error && sample.document && current && !(frame && frame.closed)) {
            // A failed main document fails the attempt it ran in, as a failed request does;
            // outside one the error policy decides (`flush`).
            const attempt = frame && frame.attempt;
            if (attempt) { if (!attempt.closed) attempt.failed = true; }
            else s.failedDocument = true;
            // It fails the transaction it ran in, which reports it as it ends.
            let own = frame;
            while (own && !own.own) own = own.parent;
            if (own && own.docFailed === undefined) {
                own.docFailed = {message: sample.name + ": " + sample.error, url: sample.url};
                if (!attempt) s.failedFrames.push(own);
            }
        }
        if (sample.unrecorded) { s.out.push(sample); return; }
        const inspect = flags & INSPECT || sample.error && flags & ERROR_DETAILS;
        if (!inspect) { s.out.push(sample); return; }
        const d = capture.details(r);
        sample.requestHeaders = d.request;
        sample.responseHeaders = d.response;
        sample.requestBody = d.body;
        sample.requestBodyBase64 = d.bodyBase64;
        sample.requestBodySize = d.bodySize;
        sample.contentType = d.contentType;
        const status = sample.status;
        // A 304 sent no body: the page used its cached copy, which is not shown.
        if (status === 304) sample.bodyError = "none was sent: the server answered 304 Not Modified and the browser used its cached copy";
        const bodyless = !r.response || status === 204 || status === 304 || status >= 300 && status < 400 || r.method === "HEAD";
        if (bodyless) { s.out.push(sample); return; }
        // Asked for after the request finished, on the pump: the flow does not wait for it,
        // but the transaction's end and the flow's end do, up to BODY_TIMEOUT.
        const fetch = withTimeout(ps.cdp.send("Network.getResponseBody", {requestId: r.id}), BODY_TIMEOUT, "response body").then(
            body => { if (body.base64Encoded) sample.bodyBase64 = body.body; else sample.body = body.body; },
            error => { sample.bodyError = firstLine(error); },
        ).then(() => {
            s.fetching.delete(fetch);
            if (frame && frame.pending) frame.pending.delete(fetch);
            s.out.push(sample);
            flush(s);
        });
        s.fetching.add(fetch);
        if (frame) (frame.pending || (frame.pending = new Set())).add(fetch);
    }
    const onEvent = (s, ps, method, params) => {
        const done = [];
        const started = capture.feed(ps.page, method, params, done);
        if (started) {
            started.start = {frame: owner(s), root: s.vu.__scope};
            // Chromium's wall clock beside its monotonic one, and the page's latest main
            // document: what a page-load mark is placed and counted by.
            if (params.wallTime > 0) ps.wall = params.wallTime - params.timestamp;
            if (started.document) ps.document = started.start;
            if (started.ignored !== undefined && ps.inspect) tally(s, started.start, started.ignored, "ignored");
        }
        if (ps.metrics && method === "Network.requestWillBeSent") onMetric(s, ps, method, params);
        if (done.length) {
            const flags = __browserCapture();
            for (const r of done) if (r.start) emit(s, ps, r, flags);
        }
    };
    // Network buffers Chromium keeps for `getResponseBody`: none when no body is fetched.
    const buffers = flags => flags & INSPECT ? {maxTotalBufferSize: 64 << 20, maxResourceBufferSize: 16 << 20}
        : flags & ERROR_DETAILS ? {maxTotalBufferSize: 8 << 20, maxResourceBufferSize: 1 << 20}
        : {maxTotalBufferSize: 0, maxResourceBufferSize: 0};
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
            const filter = flags & FILTER ? filterOf(s) : undefined;
            // A browser known to have no headless identity needs nothing of it.
            if (identity && identities.get(identityKey(s)) === null) identity = false;
            if (!identity && !(flags & (CAPTURE | FILTER))) return;
            const cdp = await page.context().newCDPSession(page);
            // Side by side with what capture sends, before the page is used.
            const identified = identity ? identityOf(s, cdp).then(found => found && identify(cdp, found))
                .catch(e => log.warn("browser: a page keeps the browser's headless identity: " + firstLine(e))) : undefined;
            if (!(flags & CAPTURE)) {
                await Promise.all([filtering(s, cdp, filter, false), identified]);
                return;
            }
            await capturing(s, page, cdp, flags, filter);
            await identified;
        })().catch(e => log.warn("browser: " + (__browserCapture() & CAPTURE ? "requests of a page are not recorded" : "requests of a page are not blocked") + ": " + firstLine(e)));
        s.pages.set(page, attached);
        return attached;
    };
    const capturing = async (s, page, cdp, flags, filter) => {
        const ps = {cdp, page: capture.page(undefined, filter), inspect: !!(flags & INSPECT)};
        for (const event of capture.EVENTS) cdp.on(event, params => {
            try { onEvent(s, ps, event, params); } catch (e) { log.error("browser: " + event + ": " + (e && e.stack || e)); }
        });
        // In this order: no request is seen before the main frame is known.
        ps.page.mainFrame = (await cdp.send("Page.getFrameTree")).frameTree.frame.id;
        await cdp.send("Network.enable", {...buffers(flags), maxPostDataSize: 65536});
        if (filter) await filtering(s, cdp, filter, true);
        if (flags & INSPECT) await marks(s, ps);
        if (selectedMetrics(flags).length) await measure(s, ps);
        page.once("close", () => {
            capture.clear(ps.page);
            if (ps.metrics) { finalise(s, ps); s.metricPages.delete(ps); }
        });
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
    // `channel`: the page's session, or a frame's reached through it (`send`, `on`).
    const identify = (channel, override) => {
        const children = new Map();
        channel.on("Target.attachedToTarget", e => {
            const sessionId = e.sessionId, type = e.targetInfo && e.targetInfo.type;
            const send = (method, params) => channel.send("Target.sendMessageToTarget",
                {sessionId, message: JSON.stringify({id: ++childMessage, method, params})}).catch(() => {});
            if (type === "iframe") {
                // A frame in a process of its own: its own frames and workers too.
                const handlers = new Map();
                const child = {send, on: (event, fn) => handlers.set(event, [...(handlers.get(event) || []), fn]), handlers};
                children.set(sessionId, child);
                identify(child, override).catch(() => {});
            } else {
                send("Network.setUserAgentOverride", override);
            }
            send("Runtime.runIfWaitingForDebugger", {});
        });
        channel.on("Target.detachedFromTarget", e => { children.delete(e.sessionId); });
        channel.on("Target.receivedMessageFromTarget", e => {
            const child = children.get(e.sessionId);
            if (!child) return;
            let message;
            try { message = JSON.parse(e.message); } catch (_) { return; }
            for (const fn of message.method && child.handlers.get(message.method) || []) {
                try { fn(message.params); } catch (error) { log.error("browser: " + message.method + ": " + (error && error.stack || error)); }
            }
        });
        return Promise.all([channel.send("Emulation.setUserAgentOverride", override), channel.send("Target.setAutoAttach", AUTO_ATTACH)]);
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

    // ---- page metrics: FCP, LCP, CLS, INP, DOMContentLoaded and Load of each page load ----
    // `browser-metrics.js` turns the page's events into metrics. A page load's metrics belong
    // to what was open on the main branch when its navigation started (as its document's
    // request does); an INP to what was open when its interactions started. They reach the
    // engine as custom samples (`__browserMetrics`): FCP, DOMContentLoaded and Load as they
    // come, LCP, CLS and INP when the load is finalised (`browser-metrics.js`), at the latest
    // when the iteration ends (`finish`, which the engine calls also when it stops the user).
    const outside = s => {
        const root = s.vu.__scope;
        if (!s.outside || s.outside.root !== root) s.outside = {root, tx: -1, attempt: undefined, name: undefined};
        return s.outside;
    };
    // Only what the selected metrics need is switched on, by mechanism: lifecycle events give
    // FCP, DOMContentLoaded and Load together; the performance timeline LCP and CLS, one entry
    // type each; the interaction script INP. A run records the selected metrics; a validation
    // also shows what a mechanism that is on gives for nothing (all three lifecycle times).
    const measure = async (s, ps) => {
        const flags = __browserCapture(), selected = selectedMetrics(flags);
        const lifecycle = selected.some(m => LIFECYCLE_METRICS.includes(m));
        const types = [selected.includes("LCP") && "largest-contentful-paint", selected.includes("CLS") && "layout-shift"].filter(Boolean);
        ps.shown = new Set(flags & INSPECT && lifecycle ? [...selected, ...LIFECYCLE_METRICS] : selected);
        ps.metrics = metrics.page(ps.page.mainFrame);
        ps.metrics.owner = () => owner(s) || outside(s);
        ps.metrics.waits = LIFECYCLE_METRICS.filter(m => ps.shown.has(m));
        for (const event of metrics.EVENTS) ps.cdp.on(event, params => {
            try { onMetric(s, ps, event, params); } catch (e) { log.error("browser: " + event + ": " + (e && e.stack || e)); }
        });
        s.metricPages.add(ps);
        const calls = [];
        // The Page domain says when a document commits (`frameNavigated`): every metric needs it.
        calls.push(ps.cdp.send("Page.enable"));
        if (lifecycle) calls.push(ps.cdp.send("Page.setLifecycleEventsEnabled", {enabled: true}));
        if (types.length) calls.push(ps.cdp.send("PerformanceTimeline.enable", {eventTypes: types}));
        if (selected.includes("INP")) calls.push(
            ps.cdp.send("Runtime.enable"),
            ps.cdp.send("Runtime.addBinding", {name: metrics.BINDING, executionContextName: metrics.WORLD}),
            ps.cdp.send("Page.addScriptToEvaluateOnNewDocument", {source: metrics.SCRIPT, worldName: metrics.WORLD, runImmediately: true}),
        );
        await Promise.all(calls);
    };
    const onMetric = (s, ps, method, params) => {
        const out = [];
        metrics.feed(ps.metrics, method, params, out);
        if (method === "Runtime.bindingCalled" && metrics.outstanding(ps.metrics)) s.announced = __browserNow();
        // A validation names the largest contentful element, while it is still there.
        if (method === "PerformanceTimeline.timelineEventAdded" && __browserCapture() & INSPECT) describe(ps, params.event);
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
                retry: f.attempt ? f.attempt.id : -1, parent: f.name,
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
    // `vu.browser().newContext()`, has its pages attached.
    // `identity`: its pages identify as the regular Chrome the browser is.
    const watch = (s, context, identity) => {
        if (identity) identifyRequests(s, context);
        if (!identity && !(__browserCapture() & (CAPTURE | FILTER))) return;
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
            const made = await newContext.apply(this, args);
            // The setting in force, unless the context has a user agent of its own.
            const options = args[0];
            watch(s, made, JSON.parse(__browserOptions()).identity === true && !(options && options.userAgent));
            return made;
        };
    };
    // The flow's end waits for body fetches still under way, at most BODY_TIMEOUT, so their
    // samples are recorded in the scope they ran in; before that, at most METRICS_WAIT for a
    // page load's lifecycle metrics or an interaction's entry still to come.
    const settle = (vu, run) => {
        const s = sessions.get(vu);
        if (!s) return run;
        const wait = async () => {
            if (s.metricPages.size && pendingMetrics(s)) await settleMetrics(s, METRICS_WAIT, true);
            if (s.fetching.size) { await Promise.allSettled([...s.fetching]); flush(s); }
        };
        return run.then(async value => { await wait(); return value; }, async error => { await wait(); throw error; });
    };

    // ---- what a transaction that used the browser reports as it ends ----
    // One error per failure: the transaction whose body threw it, or whose main document
    // failed, reports it; one that passes on an error a nested transaction reported reports
    // none. With the error (when a sink stores it), and in a validation run for every such
    // transaction, a screenshot of the user's page, taken after the transaction's end.
    const SHOT_TIMEOUT = 5000;
    // After the error policy ended the scope: within the 5 s the stopping flow is given.
    const HELD_SHOT_TIMEOUT = 4000;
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
        // A failed main document came first: the rest of the transaction ran on its page.
        if (f.docFailed !== undefined) message = f.docFailed.message;
        const shot = __browserShots(message !== undefined);
        if (message === undefined && shot === undefined && !f.filtered) return undefined;
        const scope = f.root;
        return (async () => {
            const record = {};
            if (f.filtered) record.filtered = tallied(f.filtered);
            const page = userPage(s);
            if (message !== undefined) {
                record.message = message;
                record.url = f.docFailed !== undefined ? f.docFailed.url : page ? urlOf(page) : "";
            }
            if (shot !== undefined && page) {
                const options = JSON.parse(shot);
                try {
                    const image = await withTimeout(page.screenshot({type: options.type, quality: options.quality, timeout}), timeout + 250, "screenshot");
                    record.image = image.toString("base64");
                    record.mimeType = "image/" + options.type;
                    record.show = !!options.show;
                } catch (e) { log.warn("browser: no screenshot of the page: " + firstLine(e)); }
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
    // The transaction of a failed main document reports as the error policy ends the scope:
    // its end is now, and the stopping flow goes on pumping until the screenshot is taken.
    const hold = (s, f) => {
        if (f.tx >= 0) __browserTxMark(f.tx);
        const previous = flowContextGet();
        flowContextSet({vu: s.vu, root: f.root, tx: -1, hook: false, shot: true});
        let ending;
        try { ending = finish(s, f, false, undefined, HELD_SHOT_TIMEOUT); } finally { flowContextSet(previous); }
        if (!ending) return;
        if (!s.holding++) __browserHold(true);
        f.shooting = ending.finally(() => { if (--s.holding === 0) __browserHold(false); });
    };

    // ---- the session's browser, context and page ----
    const plainColors = new Proxy(Object.create(null), {get: (_, key) => key === "enabled" ? false : text => text});
    // A browser call in a transaction: it and the transactions around it used the browser.
    const used = c => { for (let f = c.frame; f && !f.used; f = f.parent) f.used = true; };
    // One promise per thing being made, so parallel branches asking at once share it.
    const once = (s, key, make) => s.pending[key] || (s.pending[key] = make().finally(() => { s.pending[key] = undefined; }));
    const usable = s => { if (s.closed !== undefined) throw new Error(s.closed); };
    const connect = s => s.browser ? Promise.resolve(s.browser) : once(s, "browser", async () => {
        await __browserConnect();
        const conn = client.createConnection();
        // Playwright colours its call logs for a terminal; results and diagnostics get them
        // as plain text.
        conn._platform = {...conn._platform, colors: plainColors};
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
        s.browser = browser;
        return browser;
    });
    const context = s => s.context ? Promise.resolve(s.context) : once(s, "context", async () => {
        const browser = await connect(s);
        const options = JSON.parse(__browserOptions());
        const made = await browser.newContext(options.context);
        if (options.timeout !== undefined) made.setDefaultTimeout(options.timeout);
        if (options.navigationTimeout !== undefined) made.setDefaultNavigationTimeout(options.navigationTimeout);
        made.once("close", () => { if (s.context === made) { s.context = null; s.page = null; } });
        s.context = made;
        return made;
    });
    const page = s => s.page && !s.page.isClosed() ? Promise.resolve(s.page) : once(s, "page", async () => {
        const made = await (await context(s)).newPage();
        s.page = made;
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
            // Messages queued while no scope was open are dispatched from here on.
            arm(s, scope);
            return get(s);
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
            s.frames.clear();
            s.fetching.clear();
            s.failedFrames = [];
            s.reported = undefined;
            s.holding = 0;
        },
        frameOpen: open,
        frameClose: close,
        settle,
        finish: finishMetrics,
    }));
})();
