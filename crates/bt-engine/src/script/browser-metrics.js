"use strict";
// Page metrics: one page's Chrome DevTools events, in the order they arrive, become the
// metrics of each full page load (a main-frame navigation to a new document). Like
// `browser-capture.js` this is a pure function of the event sequence, so recorded sequences
// can be fed through it in a test (crates/bt-engine/tests/browser_metrics.rs); `browser.js`
// decides what a metric belongs to and hands it to the engine.
//
// Where each comes from, on the page's CDP session (what Chromium 145 delivers):
// - The navigation's start: its main-frame document's first `Network.requestWillBeSent`
//   (the first hop of a redirect chain), on Chromium's monotonic and wall clocks; its commit:
//   `Page.frameNavigated` or its first lifecycle event.
// - FCP, DOMContentLoaded, Load: `Page.lifecycleEvent` (`firstContentfulPaint`,
//   `DOMContentLoaded`, `load`), with the navigation's `loaderId`. Final when they arrive.
// - LCP and CLS: `PerformanceTimeline.timelineEventAdded` (`largest-contentful-paint`,
//   `layout-shift`); Chromium 145 accepts no other entry type there. They change until the
//   page load is finalised.
// - INP: Chromium reports no event timing over CDP. A small script in an isolated world (the
//   page's own scripts cannot see it) observes `event` and `first-input` entries and the
//   trusted `pointerdown` and `keydown` that start an interaction, and reports them through
//   a CDP binding (`Runtime.bindingCalled`).
//
// `feed(p, method, params, out)` takes one event and returns the page load it started, if
// any; each metric it finishes is pushed to `out` as `{load, name, value, unit, tag?, url?,
// node?}`. `finalise(p, out)` finalises the page's current load: its LCP and CLS, and the INP
// of the interactions so far. A load is finalised once: when the next document commits, when
// the page closes, or when the iteration ends (`browser.js`); later paint and shift events of
// it are ignored. Interactions are tagged with `p.owner()` as they start (what `browser.js`
// attributes an INP to), and each finalisation reports, per tag, the INP of those since the
// one before.
globalThis.__btPageMetrics = (() => {
    // The binding and the isolated world the interaction script runs in.
    const BINDING = "__btPageMetric", WORLD = "__bt_metrics";
    // Interactions shorter than this are not reported (the smallest threshold Chromium takes).
    const THRESHOLD = 16;
    const SCRIPT = `(() => {
        const report = globalThis.${BINDING};
        if (typeof report !== "function") return;
        const send = v => { try { report(JSON.stringify(v)); } catch (_) {} };
        for (const type of ["pointerdown", "keydown"]) addEventListener(type, e => { if (e.isTrusted) send(["i", e.timeStamp]); }, {capture: true, passive: true});
        const seen = list => { for (const e of list.getEntries()) if (e.interactionId) send(["e", e.interactionId, e.duration, e.startTime]); };
        try {
            const events = new PerformanceObserver(seen), first = new PerformanceObserver(seen);
            events.observe({type: "event", durationThreshold: ${THRESHOLD}, buffered: true});
            first.observe({type: "first-input", buffered: true});
            // Entries not yet delivered when the page goes (a click that navigates).
            addEventListener("pagehide", () => {
                seen({getEntries: () => events.takeRecords()});
                seen({getEntries: () => first.takeRecords()});
            }, {capture: true});
        } catch (_) {}
    })();`;
    const TIMELINE = Object.freeze(["largest-contentful-paint", "layout-shift"]);
    const LIFECYCLE = {firstContentfulPaint: "FCP", DOMContentLoaded: "DOMContentLoaded", load: "Load"};
    // An interaction's first entry matches the announcement made up to this many ms after it
    // (both are the event's `timeStamp`; the margin is rounding).
    const MATCH_MS = 1;

    // `waits`: the lifecycle metrics (FCP, DOMContentLoaded, Load) `outstanding` counts while
    // they are still to come.
    const page = mainFrame => ({mainFrame, loads: new Map(), current: undefined, owner: () => undefined, waits: []});
    const load = (id, e) => ({
        id, url: e.request.url, ts: e.timestamp, wall: e.wallTime, owner: undefined,
        committed: false, final: false, done: new Set(), fcp: undefined, lcp: undefined,
        lcpUrl: undefined, lcpNode: undefined,
        // CLS: the largest session window so far, and the one open.
        cls: 0, window: undefined,
        // Interactions: announced starts, and the longest entry per interaction id.
        started: [], interactions: new Map(),
    });
    const emit = (out, l, name, value, unit, extra) => {
        if (l.done.has(name) || !(value >= 0)) return;
        l.done.add(name);
        out.push({load: l, name, value, unit, ...extra});
    };
    // The INP of a set of interaction durations: the longest, leaving out one of the longest
    // for every 50 interactions (web-vitals' approximation of the 98th percentile).
    const inp = durations => {
        durations.sort((a, b) => b - a);
        return durations[Math.min(durations.length - 1, Math.floor(durations.length / 50))];
    };
    const flushInteractions = (l, out) => {
        const byTag = new Map();
        for (const i of l.interactions.values()) {
            let list = byTag.get(i.tag);
            if (!list) byTag.set(i.tag, list = []);
            list.push(i.duration);
        }
        l.interactions.clear();
        l.started = [];
        for (const [tag, durations] of byTag) out.push({load: l, name: "INP", value: inp(durations), unit: "ms", tag});
    };
    function finish(l, out) {
        if (!l.final) {
            l.final = true;
            if (l.lcp !== undefined) {
                // The first contentful paint is an LCP candidate: LCP is never earlier.
                const value = l.fcp !== undefined ? Math.max(l.lcp, l.fcp) : l.lcp;
                emit(out, l, "LCP", value, "ms", {url: l.lcpUrl, node: l.lcpNode});
            }
            if (l.committed) emit(out, l, "CLS", l.cls, "score");
        }
        flushInteractions(l, out);
    }
    function finalise(p, out) {
        if (p.current) finish(p.current, out);
    }
    const commit = (p, l, out) => {
        if (p.current === l) return;
        if (p.current) finish(p.current, out);
        // Loads that started before this one and never committed (a download, a 204) end.
        for (const [id, other] of p.loads) if (other !== l) p.loads.delete(id);
        p.current = l;
        l.committed = true;
    };

    const handlers = {
        "Network.requestWillBeSent"(p, e) {
            if (e.frameId !== p.mainFrame || String(e.type).toLowerCase() !== "document" || !(e.wallTime > 0)) return undefined;
            const id = e.loaderId || e.requestId;
            const known = p.loads.get(id);
            // A redirect: the navigation started with its first hop.
            if (known) { known.url = e.request.url; return undefined; }
            const l = load(id, e);
            l.owner = p.owner();
            p.loads.set(id, l);
            return l;
        },
        "Page.lifecycleEvent"(p, e, out) {
            if (e.frameId !== p.mainFrame) return;
            const l = p.loads.get(e.loaderId);
            if (!l) return;
            commit(p, l, out);
            const name = LIFECYCLE[e.name];
            if (!name || l.final) return;
            const value = (e.timestamp - l.ts) * 1000;
            if (name === "FCP" && l.fcp === undefined) l.fcp = value;
            emit(out, l, name, value, "ms");
        },
        // The document committed (also without lifecycle events, which only FCP,
        // DOMContentLoaded and Load need).
        "Page.frameNavigated"(p, e, out) {
            const f = e.frame;
            if (!f || f.parentId || f.id !== p.mainFrame) return;
            const l = p.loads.get(f.loaderId);
            if (l) commit(p, l, out);
        },
        "PerformanceTimeline.timelineEventAdded"(p, params) {
            const e = params.event, l = p.current;
            if (!e || e.frameId !== p.mainFrame || !l || l.final) return;
            if (e.type === "largest-contentful-paint") {
                const d = e.lcpDetails || {};
                const at = d.renderTime > 0 ? d.renderTime : d.loadTime > 0 ? d.loadTime : e.time;
                l.lcp = at * 1000 - l.wall * 1000;
                l.lcpUrl = d.url || undefined;
                l.lcpNode = d.nodeId;
            } else if (e.type === "layout-shift") {
                const d = e.layoutShiftDetails;
                if (!d || d.hadRecentInput || !(d.value > 0)) return;
                // Session windows: shifts less than 1 s apart, a window at most 5 s long.
                const at = e.time * 1000, w = l.window;
                if (w && at - w.last < 1000 && at - w.first < 5000) { w.value += d.value; w.last = at; }
                else l.window = {first: at, last: at, value: d.value};
                l.cls = Math.max(l.cls, l.window.value);
            }
        },
        "Runtime.bindingCalled"(p, e) {
            if (e.name !== BINDING) return;
            const l = p.current;
            if (!l) return;
            let m;
            try { m = JSON.parse(e.payload); } catch (_) { return; }
            if (!Array.isArray(m)) return;
            if (m[0] === "i") {
                l.started.push({at: Number(m[1]), tag: p.owner(), answered: false});
                if (l.started.length > 200) l.started.shift();
            } else if (m[0] === "e") {
                const [, id, duration, start] = m;
                if (!(duration >= 0)) return;
                const known = l.interactions.get(id);
                if (known) { known.duration = Math.max(known.duration, duration); return; }
                // The interaction belongs where its first event was announced.
                let from;
                for (let i = l.started.length - 1; i >= 0; i--) {
                    if (l.started[i].at <= start + MATCH_MS) { from = l.started[i]; break; }
                }
                if (from) from.answered = true;
                l.interactions.set(id, {duration, tag: from ? from.tag : p.owner()});
            }
        },
    };
    const EVENTS = Object.freeze(Object.keys(handlers).filter(m => !m.startsWith("Network.")));
    function feed(p, method, params, out) {
        const handler = handlers[method];
        return handler && params ? handler(p, params, out) : undefined;
    }
    // What may still come for the page's current load: `"load"`, one of its `waits` (a page
    // that never paints or never loads keeps it, so the caller bounds the wait);
    // `"interaction"`, the entry of the last interaction that started (none comes for one
    // shorter than THRESHOLD); or false.
    const outstanding = p => {
        const l = p.current;
        if (!l) return false;
        if (!l.final && p.waits.some(name => !l.done.has(name))) return "load";
        const last = l.started[l.started.length - 1];
        return !!last && !last.answered && "interaction";
    };
    return Object.freeze({page, feed, finalise, outstanding, EVENTS, TIMELINE, BINDING, WORLD, SCRIPT});
})();
