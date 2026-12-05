"use strict";
// Page stats, in a validation only: what the main thread of a transaction's pages did while it
// ran, the state of its pages at its end, and the long animation frames the pages had. Like
// `browser-metrics.js` this holds only pure functions of what the browser sent, so recorded
// sequences can be fed through it in a test (crates/bt-engine/tests/browser_stats.rs);
// `browser.js` decides when to read and what a number belongs to, and hands it to the engine.
//
// Where each comes from, on the page's CDP session (what Chromium 159 delivers):
// - Main-thread work: `Performance.getMetrics` after `Performance.enable` (an empty list before
//   it), with `TaskDuration`, `ScriptDuration`, `LayoutDuration` and `RecalcStyleDuration` in
//   seconds and `LayoutCount` and `RecalcStyleCount`, all cumulative since the enable. They are
//   the renderer process's: a navigation that swaps the process (every cross-site one) starts
//   them again from zero. So a page keeps a running total (`page`, `feed`): each reading adds
//   per counter what it grew since the reading before, or all of it when it is lower (a new
//   process). A transaction's share is the total at its end minus the total at its start;
//   `browser.js` reads at both, and at each main-frame document request (the old process's last
//   reading) and commit (the new process's first), so a swap loses little.
// - The page's state: the same reply's `Nodes`, `Documents`, `Frames`, `JSEventListeners`,
//   `JSHeapUsedSize` and `JSHeapTotalSize`, and the main document's element count (ELEMENTS).
// - Long animation frames: a small script in an isolated world (SCRIPT, the page's own scripts
//   cannot see it) observes `long-animation-frame` entries, or `longtask` where those are not
//   supported, and reports each one that blocked (`blockingDuration` above 0) through a CDP
//   binding (`Runtime.bindingCalled`), tagged `"f"`: `["f", epochMs, duration, blocking,
//   scripts, href]`, `epochMs` the frame's start on the page's wall clock, `scripts` the longest
//   SCRIPTS as `[invoker, invokerType, sourceURL, sourceFunctionName, duration]`. `longFrame`
//   reads one. The binding and world are not the INP script's (`browser-metrics.js`): each
//   ignores the other's calls.
globalThis.__btPageStats = (() => {
    const BINDING = "__btPageStat", WORLD = "__bt_stats";
    // The scripts a long frame shows, longest first; a task blocks past this many ms.
    const SCRIPTS = 5, TASK_MS = 50;
    // The longest text of a script's field kept.
    const TEXT = 1000;
    const SCRIPT = `(() => {
        const report = globalThis.${BINDING};
        // The script runs in every frame of the page; only the main frame's reports.
        if (typeof report !== "function" || globalThis.top !== globalThis) return;
        const send = v => { try { report(JSON.stringify(v)); } catch (_) {} };
        const types = typeof PerformanceObserver === "function" && PerformanceObserver.supportedEntryTypes || [];
        const loaf = types.includes("long-animation-frame");
        if (!loaf && !types.includes("longtask")) return;
        const text = v => typeof v === "string" ? v : "";
        const seen = list => {
            for (const e of list.getEntries()) {
                const blocking = loaf ? e.blockingDuration : e.duration - ${TASK_MS};
                if (!(blocking > 0)) continue;
                const scripts = loaf ? Array.from(e.scripts || []).sort((a, b) => b.duration - a.duration).slice(0, ${SCRIPTS})
                    .map(s => [text(s.invoker), text(s.invokerType), text(s.sourceURL), text(s.sourceFunctionName), s.duration]) : [];
                send(["f", performance.timeOrigin + e.startTime, e.duration, blocking, scripts, String(location.href)]);
            }
        };
        try {
            const observer = new PerformanceObserver(seen);
            observer.observe({type: loaf ? "long-animation-frame" : "longtask", buffered: true});
            // Entries not yet delivered when the page goes (a click that navigates).
            addEventListener("pagehide", () => seen({getEntries: () => observer.takeRecords()}), {capture: true});
        } catch (_) {}
    })();`;
    // The main document's elements, exactly; `Nodes` counts text nodes and what is not yet
    // collected too.
    const ELEMENTS = `document.getElementsByTagName("*").length`;
    // Resolves once the page has presented a frame and run a task after it (at most 200 ms):
    // the long frames before it were handed to the observer by then, so their binding calls
    // arrive ahead of this call's reply.
    const FLUSH = `new Promise(done => { requestAnimationFrame(() => setTimeout(done, 0)); setTimeout(done, 200); })`;

    const COUNTERS = Object.freeze(["TaskDuration", "ScriptDuration", "LayoutDuration", "RecalcStyleDuration", "LayoutCount", "RecalcStyleCount"]);
    const number = v => typeof v === "number" && Number.isFinite(v);
    const zero = () => { const t = {}; for (const name of COUNTERS) t[name] = 0; return t; };
    // A page's running totals. `rebase`: the next reading is where they count from (a session
    // handed to a new user: what the page did before is no one's).
    const page = (rebase = false) => ({previous: undefined, total: zero(), rebase});
    // A `Performance.getMetrics` reply as `{ name: value }`; undefined when it has none.
    const reading = reply => {
        const list = reply && reply.metrics;
        if (!Array.isArray(list) || !list.length) return undefined;
        const r = {};
        for (const m of list) if (m && typeof m.name === "string" && number(m.value)) r[m.name] = m.value;
        return r;
    };
    // Adds a reading to page `p`'s totals. Returns the totals now and the reading as the page's
    // state (`gauges`, undefined when the reply had none: Performance not enabled yet).
    const feed = (p, reply) => {
        const r = reading(reply);
        if (r && p.rebase) { p.rebase = false; p.previous = r; }
        else if (r) {
            for (const name of COUNTERS) {
                const now = r[name];
                if (now === undefined) continue;
                const before = p.previous && p.previous[name];
                // Lower than before: a new renderer process, counting from zero.
                p.total[name] += before === undefined || now < before ? now : now - before;
            }
            p.previous = r;
        }
        return {total: {...p.total}, gauges: r};
    };
    // What the totals grew from `start` (undefined: from zero, a page opened since) to `end`.
    const delta = (start, end) => {
        const d = {};
        for (const name of COUNTERS) d[name] = Math.max(0, end[name] - (start ? start[name] : 0));
        return d;
    };
    const tenth = v => Math.round(v * 10) / 10;
    // Seconds to milliseconds, to a tenth.
    const ms = s => Math.round(s * 10000) / 10;
    // One page's state at a transaction's end; a counter Chromium did not give is left out.
    const pageEntry = (path, gauges, elements) => {
        const e = {page: path};
        if (number(elements)) e.elements = elements;
        const g = gauges || {};
        for (const [key, name] of [["nodes", "Nodes"], ["listeners", "JSEventListeners"], ["documents", "Documents"],
            ["frames", "Frames"], ["heapUsed", "JSHeapUsedSize"], ["heapTotal", "JSHeapTotalSize"]]) {
            if (number(g[name])) e[key] = g[name];
        }
        return e;
    };
    // A transaction's record: the deltas of its pages summed, and their entries.
    const summary = (deltas, pages) => {
        const sum = name => deltas.reduce((total, d) => total + d[name], 0);
        return {
            cpu: {taskMs: ms(sum("TaskDuration")), scriptMs: ms(sum("ScriptDuration")),
                layoutMs: ms(sum("LayoutDuration")), styleMs: ms(sum("RecalcStyleDuration"))},
            layouts: Math.round(sum("LayoutCount")), styleRecalcs: Math.round(sum("RecalcStyleCount")),
            pages,
        };
    };
    const cut = v => typeof v === "string" && v ? (v.length > TEXT ? v.slice(0, TEXT) : v) : undefined;
    // A binding call's payload as a long frame: `{ epochMs, durationMs, blockingMs, scripts?,
    // url? }`, or undefined for anything else (another tag, a frame that did not block, a
    // malformed message).
    const longFrame = payload => {
        let m;
        try { m = JSON.parse(payload); } catch (_) { return undefined; }
        if (!Array.isArray(m) || m[0] !== "f") return undefined;
        const [, start, duration, blocking, scripts, href] = m;
        if (!number(start) || !(start > 0) || !number(duration) || !(duration >= 0) || !number(blocking) || !(blocking > 0)) return undefined;
        const r = {epochMs: start, durationMs: tenth(duration), blockingMs: tenth(blocking)};
        const list = (Array.isArray(scripts) ? scripts : [])
            .filter(s => Array.isArray(s) && number(s[4]) && s[4] >= 0)
            .sort((a, b) => b[4] - a[4]).slice(0, SCRIPTS)
            .map(([invoker, invokerType, url, fn, d]) => {
                const s = {};
                for (const [key, value] of [["invoker", invoker], ["invokerType", invokerType], ["url", url], ["function", fn]]) {
                    const v = cut(value);
                    if (v !== undefined) s[key] = v;
                }
                s.durationMs = tenth(d);
                return s;
            });
        if (list.length) r.scripts = list;
        const url = cut(href);
        if (url !== undefined) r.url = url;
        return r;
    };
    return Object.freeze({page, feed, delta, summary, pageEntry, longFrame, COUNTERS, BINDING, WORLD, SCRIPT, ELEMENTS, FLUSH, SCRIPTS});
})();
