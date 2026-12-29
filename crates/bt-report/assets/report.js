"use strict";
const payload = JSON.parse(document.getElementById("report-data").textContent);
const pair = Array.isArray(payload) ? payload[0] : null;
const view = new URLSearchParams(location.search).get("view");
const side = view === "B" ? 1 : 0;
const comparing = pair && !["A", "B"].includes(view);
const report = pair ? pair[side] : payload;
const { run, scenario, totals, finalStatistics, series } = report;
const ticks = comparing ? comparisonGrid(pair) : report.ticks;
const thresholds = comparing ? pair.flatMap((r) => r.thresholds) : report.thresholds;
const intervalSeconds = comparing ? Math.max(...pair.map((r) => r.intervalSeconds)) : report.intervalSeconds;
if (pair) {
  const tabs = document.createElement("div");
  tabs.className = "seg compare-tabs";
  for (const name of ["Compare", "A", "B"]) {
    const button = document.createElement("button");
    button.textContent = name === "Compare" ? name : "Test " + name;
    button.classList.toggle("on", comparing ? name === "Compare" : view === name);
    button.onclick = () => {
      location.search = "?view=" + name;
    };
    tabs.append(button);
  }
  document.querySelector(".crumb").replaceWith(tabs);
}
const $ = (s) => document.querySelector(s),
  $$ = (s) => [...document.querySelectorAll(s)],
  fmt = (n, digits = 3) =>
    Number.isFinite(n) ? n.toLocaleString("en-US", { maximumFractionDigits: digits }) : "—",
  css = (k) =>
    getComputedStyle(document.documentElement)
      .getPropertyValue("--" + k)
      .trim();
const timingDigits = (r) => (r.run.metricsPrecision === "microseconds" ? 3 : 0);
const msDigits = timingDigits(report);
const axisDigits = comparing ? Math.max(...pair.map(timingDigits)) : msDigits;
function timingOrMetric(n, unit, digits = msDigits) {
  return fmt(n, unit === " ms" ? digits : 2);
}
function observedValue(t, r) {
  if (t.observed == null) return t.reason ?? "—";
  if (t.metric.endsWith("Ms")) {
    const value = fmt(t.observed, timingDigits(r));
    // Keep a close threshold verdict understandable without inventing precision.
    if (t.observed !== t.limit && value === fmt(t.limit, timingDigits(r)))
      return (t.observed > t.limit ? "> " : "< ") + t.limit;
    return value;
  }
  return t.limit !== t.observed && fmt(t.observed) === fmt(t.limit) ? String(t.observed) : fmt(t.observed);
}
const paths = {
  menu: "M3 5h18M3 12h18M3 19h18",
  layers: "M12 2 2 7l10 5 10-5zM2 12l10 5 10-5M2 17l10 5 10-5",
  project: "M2 6q0-2 2-2h6l2 3h8q2 0 2 2v9q0 2-2 2H4q-2 0-2-2z",
  calendar: "M5 5h14q2 0 2 2v12q0 2-2 2H5q-2 0-2-2V7q0-2 2-2M7 3v4m10-4v4M3 10h18",
  clock: "M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0M12 7v5l3 2",
  print: "M6 8V3h12v5M6 17H3V8h18v9h-3M6 14h12v7H6zM17 11h1",
  sun: "M16 12a4 4 0 1 1-8 0 4 4 0 1 1 8 0M12 2v2m0 16v2M2 12h2m16 0h2M5 5l1.5 1.5m11 11L19 19M5 19l1.5-1.5m11-11L19 5",
  moon: "M20 15A9 9 0 0 1 9 3a9 9 0 1 0 11 12z",
  pass: "M22 12a10 10 0 1 1-20 0 10 10 0 1 1 20 0M7.5 12l3 3 6-6",
  fail: "M22 12a10 10 0 1 1-20 0 10 10 0 1 1 20 0M9 9l6 6m0-6-6 6",
  overview: "M3 3h7v7H3zM14 3h7v7h-7zM3 14h7v7H3zM14 14h7v7h-7z",
  pulse: "M2 12h5l3-9 4 18 3-9h5",
  thresholds: "M4 5h4v4H4zM4 15h4v4H4zM12 7h8m-8 10h8",
  request: "M3 8h18l-5-5m5 13H3l5 5",
  transactions: "M4 3h16v6H4zM4 15h16v6H4zM12 9v6",
  browser: "M3 4h18v16H3zM3 9h18M6 6.5h.2m3 0h.2",
  error: "M12 3 1.8 21h20.4zM12 9v5m0 3v.2",
  resources: "M5 5h14v14H5zM9 9h6v6H9zM9 2v3m6-3v3M9 19v3m6-3v3M2 9h3m-3 6h3m14-6h3m-3 6h3",
  info: "M22 12a10 10 0 1 1-20 0 10 10 0 1 1 20 0M12 11v5m0-9v.4",
  users:
    "M15 21v-2a5 5 0 0 0-5-5H7a5 5 0 0 0-5 5v2M12 7a3.5 3.5 0 1 1-7 0 3.5 3.5 0 1 1 7 0M16 4a3.5 3.5 0 0 1 0 7m2 3q4 1 4 6",
  speed: "M3 18a10 10 0 1 1 18 0zM11 14l6-6",
  full: "M3 9V3h6m6 0h6v6M3 15v6h6m6 0h6v-6",
  next: "M9 5l7 7-7 7",
  close: "M5 5l14 14M5 19 19 5",
  bars: "M4 20v-6m5 6V7m5 13V3m5 17V10",
};
function icon(k) {
  return (
    '<svg class="ico" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" viewBox="0 0 24 24"><path d="' +
    paths[k] +
    '"/></svg>'
  );
}
$$("[data-icon]").forEach((x) => x.insertAdjacentHTML("afterbegin", icon(x.dataset.icon)));

// Only trusted markup goes to innerHTML. Escape run labels as text even in chart tooltips.
function esc(value) {
  return String(value ?? "—")
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;")
    .replaceAll("'", "&#39;");
}
const pad = (x) => String(x).padStart(2, "0");
function duration(seconds) {
  if (!Number.isFinite(seconds)) return "—";
  let ms = Math.round(seconds * 1000);
  const hours = Math.floor(ms / 3600000),
    minutes = Math.floor(ms / 60000) % 60;
  return (
    (hours ? pad(hours) + ":" : "") +
    pad(minutes) +
    ":" +
    pad(Math.floor(ms / 1000) % 60) +
    (ms % 1000 ? "." + String(ms % 1000).padStart(3, "0") : "")
  );
}
function warmupNote(run) {
  const seconds = run.thresholdWarmupSeconds;
  return seconds ? " · first " + duration(seconds) + " of the load left out" : "";
}
const start = run.startedMs != null && !isNaN(new Date(run.startedMs)) ? new Date(run.startedMs) : null;
// Keep the exporter’s offset at the run date even when the file travels.
const offset = pair ? payload[1][side] : Number(document.body.dataset.offset);
const zoneLabel = (offset) =>
  "UTC" +
  (offset < 0 ? "-" : "+") +
  pad(Math.floor(Math.abs(offset) / 3600)) +
  ":" +
  pad(Math.floor(Math.abs(offset) / 60) % 60);
const zone = zoneLabel(offset);
// Studio can export with its own date order and a 12-hour clock.
const { date: dateFormat, hour12 } = document.body.dataset;
// `at` has the zone's offset added, so its UTC fields are the local ones.
function clockTime(at, precise) {
  const text = at.toISOString().slice(11, precise ? 23 : 19);
  if (!hour12) return text;
  const hour = at.getUTCHours();
  return (hour % 12 || 12) + text.slice(2) + (hour < 12 ? " AM" : " PM");
}
function startedText(ms, offset) {
  const at = new Date(ms + offset * 1000);
  const [year, month, day] = at.toISOString().slice(0, 10).split("-");
  const date = dateFormat
    ? dateFormat.replace("yyyy", year).replace("MM", month).replace("dd", day)
    : at.toUTCString().slice(0, 16);
  return date + " " + clockTime(at) + " " + zoneLabel(offset);
}
const started = start && startedText(+start, offset);
$("#time").options[1].textContent = "Clock time (" + zone + ")";
const failed = thresholds.filter((t) => !t.passed).length;
const samples = totals.requests;
const mixed = series.some(([k]) => k === "custom");
const incoming = report.ticks.map(t => t.rows.reduce((total, [idx, count]) =>
  series[idx]?.[0] === "message" ? total + count : total, 0));
const received = incoming.reduce((sum, n) => sum + n, 0);
function summary() {
  const title = run.name || run.test || run.id;
  $("#overview h1").textContent = title;
  document.title = title + " · BreakTest performance report";
  const status = $(".status");
  status.href = "#thresholds";
  status.classList.toggle("neutral", !thresholds.length);
  status.classList.toggle("good", !!thresholds.length && !failed);
  status.innerHTML = !thresholds.length
    ? icon("thresholds") + "No thresholds"
    : failed
      ? icon("fail") + "Thresholds failed"
      : icon("pass") + "Thresholds passed";
  const meta = [
    [
      "info",
      run.status === "stopped"
        ? "Stopped"
        : run.status === "failed" && !failed
          ? "Execution failed"
          : !["failed", "finished"].includes(run.status)
            ? run.status
            : null,
    ],
    ["project", run.test !== title && run.test],
    ["calendar", started],
    ["clock", duration(run.seconds)],
    ["error", run.scriptErrors && fmt(run.scriptErrors) + " script errors"],
    ["pulse", run.droppedArrivals && fmt(run.droppedArrivals) + " dropped arrivals"],
  ];
  $(".meta").innerHTML = meta
    .filter(([, v]) => v)
    .map(([i, v]) => "<span>" + icon(i) + esc(v) + "</span>")
    .join("");
  const metrics = [
    ["request", mixed ? "Total samples" : "Total requests", samples.count, ""],
    ["pulse", "Throughput", run.seconds > 0 ? samples.count / run.seconds : null, mixed ? " /s" : " req/s"],
    ["clock", mixed ? "Avg. time" : "Avg. response", samples.avg, " ms"],
    ["speed", mixed ? "P95 time" : "P95 response", samples.p95, " ms"],
    ["error", "Error rate", samples.count ? (100 * samples.errors) / samples.count : null, "%"],
    ["users", "Peak VUs", run.maxVus, ""],
    ...(received ? [
      ["pulse", "Messages received", received, ""],
      ["pulse", "Messages per second", run.seconds > 0 ? received / run.seconds : null, " msg/s"],
    ] : []),
  ];
  $(".metrics").innerHTML = metrics
    .map(
      ([i, l, v, u]) =>
        '<div class="metric"><label>' +
        icon(i) +
        l +
        "</label><strong>" +
        timingOrMetric(v, u) +
        (v == null ? "" : u === "%" ? u : "<small>" + u + "</small>") +
        "</strong></div>",
    )
    .join("");
  if (mixed) {
    const requests = finalStatistics.requests.reduce(
      (sum, r) => sum + (custom.has(key(r.name, r.parent)) ? 0 : r.count),
      0,
    );
    const note = document.createElement("div");
    note.className = "sub note";
    note.textContent =
      "Overview includes " +
      fmt(requests) +
      " requests and " +
      fmt(samples.count - requests) +
      " custom samples (including any browser metrics). Request thresholds cover requests only.";
    $("#overview").append(note);
  }
  const details = [
    ["Logical CPUs", run.logicalCpus],
    ["Chart interval", fmt(intervalSeconds) + " s"],
    ["Run ID", run.id],
    ["Test", run.test],
    ["Status", run.status],
    ["Started", started],
    ["Duration", duration(run.seconds)],
    ["Metrics precision", run.metricsPrecision],
    ["BreakTest", run.metadata?.version],
    ["Controller", run.metadata && [run.metadata.os, run.metadata.arch].join(" ")],
    ["Controller CPUs", run.metadata?.cpus],
    ["Controller memory (GiB)", run.metadata?.memoryBytes ? (run.metadata.memoryBytes/1073741824).toFixed(1) : null],
    ["Generators", run.metadata?.generators],
    ["Git HEAD", run.metadata?.gitCommit],
    ["Default HTTP keep-alive", run.metadata?.keepAlive == null ? null : run.metadata.keepAlive ? "Enabled" : "Disabled"],
    ["Default HTTP version", run.metadata?.httpVersion],
    ["TLS verification policy", run.metadata?.verifyTls],
    ["Default connections per host", run.metadata?.connectionsPerHost],
    ["Samples", samples.count],
    ["Failed samples", samples.errors],
    ["Transactions", totals.transactions.count],
    ["Failed transactions", totals.transactions.errors],
    ["Browser resources", run.browserResources],
    ["Script errors", run.scriptErrors],
    ["Interrupted requests", run.interrupted],
    ["Dropped arrivals", run.droppedArrivals],
    ["Raw samples", run.rawCleared ? "Cleared" : null],
    ["Error details", run.errorsCleared ? "Cleared" : null],
  ];
  $("#details tbody").innerHTML = details
    .filter(([, value]) => value != null)
    .map(
      ([name, value]) =>
        "<tr><td>" + name + "</td><td>" + esc(typeof value === "number" ? fmt(value) : value) + "</td></tr>",
    )
    .join("");
}
const thresholdMetrics = new Map(
  Object.entries({
    minMs: "Minimum",
    maxMs: "Maximum",
    avgMs: "Average",
    failedCount: "Failed count",
    errorPct: "Error rate",
    droppedArrivals: "Dropped arrivals",
    peakRpm: "Peak RPM",
  }),
);
function sampleNote(t) {
  if (t.scope !== "request" && t.scope !== "transaction") return "";
  if (t.sampleCount == null) return "<small>Sample count unavailable</small>";
  const population = /^p\d+Ms$/.test(t.metric) || t.metric === "peakRpm" ? "successful" : "completed";
  return "<small>" + fmt(t.sampleCount) + " " + population + " samples" +
    (t.limitedBelow ? " · ⚠ Limited samples (below " + fmt(t.limitedBelow) + ")" : "") + "</small>";
}
function thresholdText(t) {
  const label =
    t.scope === "server" ? t.metric : thresholdMetrics.get(t.metric) ?? t.metric.replace(/Ms$/, "").toUpperCase();
  const unit = t.metric.endsWith("Ms") ? " ms" : t.metric === "errorPct" ? "%" : "";
  const scope = t.transaction ? [t.transaction, t.name].join(" › ") : t.name || (t.scope === "test" ? "Entire test" : "All " + t.scope + "s");
  const tags = Object.entries(t.tags ?? {}).map(([k,v]) => k+"="+v);
  return { label, unit, scope: [scope,...tags].join(" · ") };
}
function verdict(t) {
  return (
    '<span class="verdict ' +
    (t.passed ? "good" : "bad") +
    '">' +
    icon(t.passed ? "pass" : "fail") +
    (t.passed ? "Passed" : "Failed") +
    "</span>"
  );
}
// Shows a select in the report's own style. The select stays in the page and keeps the choice.
function pickList(select) {
  const box = document.createElement("span");
  const button = document.createElement("button");
  const list = document.createElement("span");
  const label = select.getAttribute("aria-label");
  box.className = "pick";
  button.className = "btn";
  button.type = "button";
  button.setAttribute("role", "combobox");
  button.setAttribute("aria-haspopup", "listbox");
  button.setAttribute("aria-label", label);
  list.setAttribute("role", "listbox");
  list.setAttribute("aria-label", label);
  list.id = "pick-" + $$(".pick").length;
  button.setAttribute("aria-controls", list.id);
  const rows = [...select.options].map((option, i) => {
    const row = document.createElement("span");
    row.id = list.id + "-" + i;
    row.setAttribute("role", "option");
    row.textContent = option.textContent;
    row.onclick = () => choose(i);
    row.onmousemove = () => active !== i && mark(i);
    return row;
  });
  let active = -1;
  function mark(i) {
    active = i;
    rows.forEach((row, n) => row.classList.toggle("on", n === i));
    rows[i]?.scrollIntoView({ block: "nearest" });
    if (i < 0) button.removeAttribute("aria-activedescendant");
    else button.setAttribute("aria-activedescendant", rows[i].id);
  }
  function open(on) {
    list.hidden = !on;
    button.setAttribute("aria-expanded", on);
    mark(on ? select.selectedIndex : -1);
  }
  function show() {
    button.textContent = rows[select.selectedIndex].textContent;
    rows.forEach((row, i) => row.setAttribute("aria-selected", i === select.selectedIndex));
  }
  function choose(i) {
    open(false);
    if (i < 0 || i === select.selectedIndex) return;
    select.selectedIndex = i;
    show();
    select.onchange();
  }
  list.onmousedown = (e) => e.preventDefault();
  button.onclick = () => open(list.hidden);
  button.onblur = () => open(false);
  button.onkeydown = (e) => {
    const last = rows.length - 1;
    const to = { ArrowDown: Math.min(active + 1, last), ArrowUp: Math.max(active - 1, 0), Home: 0, End: last }[e.key];
    if (to != null) {
      e.preventDefault();
      if (list.hidden) open(true);
      else mark(to);
    } else if (!list.hidden && ["Enter", " ", "Escape"].includes(e.key)) {
      e.preventDefault();
      e.stopPropagation();
      if (e.key === "Escape") open(false);
      else choose(active);
    }
  };
  list.append(...rows);
  select.before(box);
  box.append(select, button, list);
  show();
  open(false);
}
function thresholdTable() {
  if (!thresholds.length) {
    $("#thresholds .sub").textContent = "No thresholds";
    $("#thresholds .table").hidden = true;
    $("#filters").hidden = true;
    return;
  }
  const passed = thresholds.length - failed;
  $("#thresholds .sub").textContent = passed + " of " + thresholds.length + " passed" + (comparing ? "" : warmupNote(run));
  const filters = [
    ["All", [...thresholds].sort((a, b) => a.passed - b.passed)],
    ["Failed", thresholds.filter((t) => !t.passed)],
    ["Passed", thresholds.filter((t) => t.passed)],
  ];
  function row(t) {
    const c = t.passed ? "good" : "bad";
    const { label, unit, scope } = thresholdText(t);
    const observed = t.observed == null ? "—" : esc(observedValue(t, report)) + unit;
    const relative = t.limit > 0 && t.observed != null ? Math.max(0, t.observed / t.limit) * 100 : null;
    const bar =
      relative === null
        ? "—"
        : '<div class="bar ' +
          c +
          '" title="' +
          fmt(relative) +
          '% of limit"><i style="width:' +
          Math.min(100, relative / 1.5) +
          '%"></i></div>';
    return (
      "<tr><td>" +
      verdict(t) +
      "</td><td>" +
      esc(label) +
      "</td><td>" +
      esc(scope) +
      (t.name ? "<small>" + esc(t.scope) + "</small>" : "") +
      "</td><td>" +
      esc(t.condition ?? "<=") +
      " " +
      t.limit +
      unit +
      '</td><td class="' +
      c +
      '">' +
      observed + sampleNote(t) +
      (t.reason ? "<small>" + esc(t.reason) + "</small>" : "") +
      "</td><td>" +
      bar +
      "</td></tr>"
    );
  }
  for (const [name, rules] of filters) {
    const b = document.createElement("button");
    b.textContent = name + " " + rules.length;
    b.disabled = !rules.length;
    $("#filters").append(b);
    b.onclick = () => {
      $$("#filters button").forEach((x) => x.classList.toggle("on", x === b));
      $(".rules tbody").innerHTML = rules.map(row).join("");
    };
  }
  $("#filters button").click();
}

// Time selection operates on bucket indices shared by all plots. Tick timestamps are
// bucket ends, including partial first and last intervals.
const times = ticks.map((t) => t.seconds);
const widths = times.map((end, i) => end - (times[i - 1] ?? 0));
const charts = [];
let bounds = [0, ticks.length - 1],
  expanded = null;
$("#time").hidden = !start || !ticks.length;
function stamp(t, precise = true) {
  const s = Number(t);
  if ($("#time").selectedIndex === 1 && start) {
    const date = new Date(+start + offset * 1000 + Math.round(s * 1000));
    if (!isNaN(date)) return clockTime(date, precise);
  }
  if (precise) return duration(s);
  const sec = Math.round(s);
  return sec < 60 ? sec + "s" : Math.floor(sec / 60) + "m" + (sec % 60 ? " " + (sec % 60) + "s" : "");
}
// The end of an interval of whole seconds, to the second: every interval ends the same
// fraction after the run's start, which says nothing.
function moment(t) {
  if (intervalSeconds < 1) return stamp(t);
  return $("#time").selectedIndex === 1 && start ? stamp(t, false) : duration(Math.round(t));
}
// Studio's nice steps and minimum gap, snapped to the nearest saved bucket.
function timeLabels(width) {
  const [lo, hi] = bounds,
    span = times[hi] - times[lo];
  const clock = $("#time").selectedIndex === 1;
  const base = clock ? +start / 1000 + offset : 0;
  const steps = [
    0.001, 0.002, 0.005, 0.01, 0.02, 0.05, 0.1, 0.2, 0.5, 1, 2, 5, 10, 15, 30, 60, 120, 300, 600, 900, 1800,
    3600, 7200, 21600, 43200, 86400,
  ];
  const step =
    steps.find(
      (n) =>
        n >= span / 6 &&
        n >= Math.min(span, intervalSeconds) &&
        n * width >= span * (((n < 1 ? 12 : 8) + (clock && hour12 ? 3 : 0)) * 7 + 12),
    ) || Math.max(86400, Math.ceil(span / 3));
  const labels = new Map();
  let i = lo;
  for (let n = Math.ceil((base + times[lo]) / step - 1e-8); n * step <= base + times[hi] + 1e-7; n++) {
    const t = n * step - base;
    while (i < hi && Math.abs(times[i + 1] - t) < Math.abs(times[i] - t)) i++;
    labels.set(i, stamp(t, step < 1));
  }
  if (!labels.size) labels.set(lo, stamp(times[lo], span < 1));
  return labels;
}
// Comparisons use solid A and dashed B traces. Never sum different hosts.
function stackGroup(kind) {
  return kind === "dashed" ? "B" : "A";
}
function draw(p) {
  const { c, hidden } = p;
  let series = p.series,
    unit = p.unit;
  if (unit === " Bytes/s") {
    let peak = 0;
    const totals = { A: [], B: [] };
    series.forEach((line, i) => {
      if (hidden.has(i)) return;
      const group = totals[stackGroup(line[4])];
      for (let j = bounds[0]; j <= bounds[1]; j++) {
        const value = line[2][j] ?? 0;
        group[j] = p.stacked ? (group[j] ?? 0) + value : value;
        peak = Math.max(peak, group[j]);
      }
    });
    const power = Math.min(3, Math.floor(Math.log2(Math.max(1, peak)) / 10));
    unit = " " + ["Bytes", "KiB", "MiB", "GiB"][power] + "/s";
    if (p.networkUnit !== unit) {
      p.networkUnit = unit;
      p.networkScale = 1024 ** power;
      p.refreshUnits?.();
    }
    series = series.map(([label, col, data, , kind]) => [
      label,
      col,
      data.map((n) => (n == null ? null : n / 1024 ** power)),
      unit,
      kind,
    ]);
  }
  p.refreshTotals?.();
  const labels = timeLabels(Math.max(80, c.getWidth() - 115));
  // A percentage that comes near 100 ends there.
  let peak = 0;
  if (unit === "%" && !p.stacked)
    series.forEach((line, i) => {
      if (!hidden.has(i)) for (let j = bounds[0]; j <= bounds[1]; j++) peak = Math.max(peak, line[2][j] ?? 0);
    });
  const full = peak > 80 && peak <= 100;
  const axis = (unit, side) => ({
    type: "value",
    position: side,
    scale: false,
    min: 0,
    ...(full && unit === "%" ? { max: 100, interval: 25 } : {}),
    splitNumber: 4,
    minInterval: unit === " ms" ? 10 ** -axisDigits : 0,
    axisLabel: {
      color: css("axis-color"),
      fontSize: 11,
      formatter: (v) => timingOrMetric(v, unit, axisDigits) + (p.legendType ? "" : unit),
    },
    splitLine: { show: side === "left", lineStyle: { color: css("chart-grid"), type: "dashed" } },
    alignTicks: side === "right",
  });
  const axes = [axis(unit, "left")];
  if (p.dual) axes.push(axis(" ms", "right"));
  c.setOption(
    {
      animation: false,
      textStyle: { fontFamily: "Inter, sans-serif" },
      grid: { top: 18, bottom: 38, left: 16, right: 24, containLabel: true },
      xAxis: {
        type: "category",
        data: times,
        boundaryGap: false,
        min: bounds[0],
        max: bounds[1],
        axisLabel: {
          formatter: (t) => labels.get(times.indexOf(Number(t))) ?? "",
          color: css("axis-color"),
          fontSize: 11,
          margin: 12,
          hideOverlap: true,
          interval: (i) => labels.has(i),
        },
        axisLine: { lineStyle: { color: css("border") } },
        axisTick: { show: false },
      },
      yAxis: axes,
      tooltip: {
        trigger: "axis",
        axisPointer: {
          type: "cross",
          crossStyle: { color: css("accent") },
          label: {
            backgroundColor: css("surface-2"),
            color: css("text"),
            formatter: (pointer) =>
              pointer.axisDimension === "x"
                ? stamp(pointer.value, false)
                : timingOrMetric(pointer.value, pointer.axisIndex === 1 ? " ms" : unit, axisDigits),
          },
        },
        confine: true,
        className: "graph-tip",
        hideDelay: 0,
        padding: 7,
        extraCssText: "max-width:min(300px,60%);pointer-events:none;",
        backgroundColor: css("tooltip-bg"),
        borderColor: css("border"),
        textStyle: { color: css("text"), fontSize: 12 },
        transitionDuration: 0,
        formatter: (items) => {
          if (activePlot !== p || !items.length) return "";
          const live = items
            .filter((x) => Number.isFinite(x.value) && x.value !== 0)
            .sort((a, b) => b.value - a.value);
          const totals = new Map();
          if (p.stacked)
            for (const x of items) {
              if (!Number.isFinite(x.value) || hidden.has(x.seriesIndex)) continue;
              const side = stackGroup(series[x.seriesIndex][4]);
              totals.set(side, (totals.get(side) ?? 0) + x.value);
            }
          if (!live.length && !totals.size) return "";
          const limit = c.getHeight() < 280 ? 3 : 4;
          return (
            "<b>" +
            moment(+items[0].axisValue) +
            "</b>" +
            live
              .slice(0, limit)
              .map(
                (x) =>
                  '<div class="tip-line"><span>' +
                  x.marker +
                  esc(series[x.seriesIndex][0]) +
                  "</span><b>" +
                  timingOrMetric(
                    x.value,
                    series[x.seriesIndex][3],
                    comparing ? timingDigits(pair[series[x.seriesIndex][4] === "dashed" ? 1 : 0]) : msDigits,
                  ) +
                  series[x.seriesIndex][3] +
                  "</b></div>",
              )
              .join("") +
            (live.length > limit ? "<small>+ " + (live.length - limit) + " more</small>" : "") +
            [...totals]
              .sort()
              .map(
                ([side, value]) =>
                  '<div class="tip-line stack-total"><b>' +
                  totalLabel(side) +
                  "</b><b>" +
                  fmt(value, 2) +
                  unit +
                  "</b></div>",
              )
              .join("")
          );
        },
      },
      series: series.map(([name, color, data, suffix, kind], i) => {
        let ink = color.startsWith("#") || color.startsWith("hsl") ? color : css(color);
        return {
          name: "line" + i,
          type: kind === "bar" ? "bar" : "line",
          step: kind === "step" ? "end" : false,
          showSymbol: data.filter(Number.isFinite).length < 20,
          yAxisIndex: p.dual && i === 1 ? 1 : 0,
          itemStyle: { color: ink },
          lineStyle: {
            width: comparing ? 1.6 : kind === "step" ? 1.5 : 1.15,
            color: ink,
            type: kind === "dashed" ? [5, 4] : "solid",
          },
          stack: p.stacked ? stackGroup(kind) : undefined,
          stackStrategy: "all",
          // Server charts show where the readings stopped.
          connectNulls: !p.stacked && !p.el.closest("#servers"),
          areaStyle:
            kind === "step" || kind === "area"
              ? {
                  color: ink,
                  opacity: kind === "step" ? 0.56 : 0.25,
                }
              : undefined,
          data: hidden.has(i) ? [] : data,
        };
      }),
    },
    true,
  );
}
function update() {
  charts.forEach(draw);
  $("#reset").hidden = bounds[0] === 0 && bounds[1] === ticks.length - 1;
}
$("#reset").onclick = () => {
  bounds = [0, ticks.length - 1];
  update();
};
$("#time").onchange = update;
pickList($("#time"));
function enlarge(p) {
  if (expanded) {
    expanded.el.classList.remove("zoomed");
    expanded.button.innerHTML = icon("full");
    expanded.button.title = "Expand chart (V)";
    expanded.c.resize();
    expanded = null;
    document.body.style.overflow = "";
    return;
  }
  expanded = p;
  p.el.classList.add("zoomed");
  p.button.innerHTML = icon("close");
  p.button.title = "Close expanded chart (V or Esc)";
  document.body.style.overflow = "hidden";
  p.c.resize();
}
addEventListener("keydown", (e) => {
  if (e.key.toLowerCase() === "v" && !e.repeat && !e.ctrlKey && !e.metaKey && !e.altKey) {
    if (e.target instanceof Element && e.target.closest("input,textarea,select,[contenteditable]")) return;
    const plot =
      expanded ??
      charts.find((p) => p.el.matches(":hover")) ??
      charts.find((p) => p.el.contains(document.activeElement));
    if (plot) {
      e.preventDefault();
      enlarge(plot);
    }
  }
  if (e.key === "Escape") {
    if (expanded) enlarge(expanded);
    else $("#reset").click();
    $("aside").classList.remove("open");
  }
});
let activePlot = null;
function clearPointers() {
  for (const { c } of charts) {
    c.dispatchAction({ type: "updateAxisPointer", currTrigger: "leave" });
    c.dispatchAction({ type: "hideTip" });
  }
}
// ECharts group linking forwards a raw Y value and opens every tooltip.
// Instead project the cursor onto each grid in pixel space.
function syncPointers(source, e) {
  const { c } = source;
  if (!c.containPixel({ gridIndex: 0 }, [e.offsetX, e.offsetY])) {
    clearPointers();
    return;
  }
  const grid = c.getModel().getComponent("grid").coordinateSystem.getRect();
  const ratio = (e.offsetY - grid.y) / grid.height;
  const index = c.convertFromPixel({ xAxisIndex: 0 }, e.offsetX);
  for (const other of charts) {
    if (other === source || !other.el.offsetWidth) continue;
    const box = other.el.getBoundingClientRect();
    if (box.bottom < 0 || box.top > innerHeight) continue;
    const target = other.c;
    const rect = target.getModel().getComponent("grid").coordinateSystem.getRect();
    target.dispatchAction({
      type: "updateAxisPointer",
      x: target.convertToPixel({ xAxisIndex: 0 }, index),
      y: rect.y + ratio * rect.height,
    });
  }
}
function selectSeries(p, i, toggle) {
  if (toggle) {
    if (!p.hidden.delete(i)) p.hidden.add(i);
    return;
  }
  const restore = !p.hidden.has(i) && p.hidden.size === p.series.length - 1;
  p.hidden.clear();
  if (!restore)
    p.series.forEach((_, j) => {
      if (j !== i) p.hidden.add(j);
    });
}
function plot(id, title, series, unit = "", dual = false, legendType = null) {
  if (!ticks.length || !series.length) return;
  const el = document.createElement("section");
  el.className = "plot";
  el.innerHTML =
    '<div class="panelHead"><h2>' +
    title +
    '</h2><div class="controls"><button class="icon" title="Expand chart (V)" aria-keyshortcuts="V">' +
    icon("full") +
    '</button></div></div><div class="graph" role="img" aria-label="' +
    title +
    '. Drag to zoom all charts."></div><div class="legend"></div>';
  let root = $("#" + id);
  if (!root.classList.contains("pair")) {
    if (!root.querySelector(".pair")) root.insertAdjacentHTML("beforeend", '<div class="pair"></div>');
    root = root.querySelector(".pair");
  }
  root.append(el);
  const graph = el.querySelector(".graph"),
    c = echarts.init(graph, null, { renderer: "canvas" }),
    button = el.querySelector("button");
  graph.ondblclick = () => $("#reset").click();
  const p = { c, el, button, unit, series, dual, legendType, hidden: new Set() };
  if (
    id === "resources" &&
    (unit === "%" || unit === " Bytes/s" || unit === " MiB") &&
    new Set(series.map((line) => stackGroup(line[4]))).size < series.length
  ) {
    const toggle = document.createElement("button");
    toggle.className = "btn stack-toggle";
    toggle.textContent = "Stack";
    toggle.title = "Add visible lines within each run. Legends show individual values.";
    toggle.setAttribute("aria-pressed", "false");
    toggle.onclick = () => {
      p.stacked = !p.stacked;
      toggle.setAttribute("aria-pressed", String(p.stacked));
      draw(p);
    };
    button.before(toggle);
  }
  charts.push(p);
  graph.addEventListener("pointerenter", () => {
    activePlot = p;
  });
  graph.addEventListener("pointerleave", () => {
    activePlot = null;
    clearPointers();
  });
  c.getZr().on("mousemove", (e) => syncPointers(p, e));
  button.onclick = () => enlarge(p);
  function traces(series) {
    p.hidden.clear();
    p.series = series;
    p.refreshUnits = null;
    draw(p);
    if (legendType !== "errors") statsLegend(p, legendType);
  }
  traces(series);
  let start = null,
    rect;
  const z = c.getZr(),
    bin = (x) =>
      Math.min(bounds[1], Math.max(bounds[0], Math.round(c.convertFromPixel({ xAxisIndex: 0 }, x))));
  z.on("mousedown", (e) => {
    if (!c.containPixel({ gridIndex: 0 }, [e.offsetX, e.offsetY])) return;
    start = e.offsetX;
    rect = new echarts.graphic.Rect({
      silent: true,
      z: 100,
      style: { fill: "#64b5f633" },
      shape: { x: start, y: 12, width: 0, height: c.getHeight() - 40 },
    });
    z.add(rect);
  });
  z.on("mousemove", (e) => {
    if (start != null) rect.setShape({ x: Math.min(start, e.offsetX), width: Math.abs(start - e.offsetX) });
  });
  z.on("mouseup", (e) => {
    if (start == null) return;
    z.remove(rect);
    let a = bin(start),
      b = bin(e.offsetX);
    start = null;
    if (Math.abs(a - b) >= 2) {
      bounds = [Math.min(a, b), Math.max(a, b)];
      update();
    }
  });
  z.on("globalout", () => {
    if (start != null) {
      z.remove(rect);
      start = null;
    }
  });
  new ResizeObserver(() => {
    if (graph.clientWidth && graph.clientHeight) {
      c.resize();
      draw(p);
    }
  }).observe(graph);
  return { el, traces };
}

// Only create dense arrays for visible traces. A sparse set of thousands of names
// measured once must not allocate thousands of complete timelines.
const palette = ["blue", "green", "amber", "purple", "teal", "red"];
const key = (name, parent) => JSON.stringify([name, parent ?? null]);
const custom = new Set(
  series.filter(([kind]) => kind === "custom").map(([, name, parent]) => key(name, parent)),
);
function group(kind, name) {
  if (kind === "message") return "messages";
  if (kind === "request") return "requests";
  if (kind === "transaction") return "transactions";
  // Keep these labels and the CLS scale in step with Studio's page-metrics.ts.
  if (/(^| › )CLS$/.test(name)) return "score";
  if (name.startsWith("Action › ")) return "action";
  if (/ › (FCP|LCP|INP|DOMContentLoaded|Load)$/.test(name)) return "page";
  return "custom";
}
function rate(n, i) {
  return widths[i] > 0 ? n / widths[i] : null;
}
function counter(field) {
  return ticks.map((t, i) => rate(t[field] - (ticks[i - 1]?.[field] ?? 0), i));
}
function aggregateGraphs() {
  const vus = ticks.map((t) => t.users);
  plot(
    "performance",
    "Virtual Users Over Time",
    [["Total virtual users", "blue", vus, " VUs", "step"]],
    "",
    false,
    "users",
  );
  if (received) {
    plot("performance", "Messages received per second", [
      ["Incoming messages", "blue", incoming.map(rate), " msg/s"],
    ]);
  }
  if (series.some(([k]) => k === "request")) {
    const counts = [];
    const ms = ticks.map((t) => {
      let count = 0,
        total = 0;
      for (const [idx, n, , avg] of t.rows) {
        if (series[idx][0] === "request" && avg != null) {
          total += n * avg;
          count += n;
        }
      }
      counts.push(count);
      return count ? total / count : null;
    });
    plot(
      "performance",
      "RPS vs Response Times",
      [
        ["Requests per second", "blue", counter("requests"), " req/s"],
        ["Avg. response time", "green", ms, " ms", null, summaryStats(ms, counts)],
      ],
      "",
      true,
    );
  }
}
// Gauges and rates represent intervals of unequal length. Exclude missing
// observations from both the total and the weight, but keep measured zeroes.
function summaryStats(data, weights = widths) {
  let total = 0,
    weight = 0,
    max = null;
  data.forEach((value, i) => {
    if (!Number.isFinite(value) || !(weights[i] > 0)) return;
    total += value * weights[i];
    weight += weights[i];
    max = max == null ? value : Math.max(value, max);
  });
  return [weight ? total / weight : null, max];
}
function legendValue(p, i, value) {
  if (!Number.isFinite(value)) return "—";
  const [, , , unit, kind] = p.series[i];
  if (unit === " Bytes/s") {
    const scaled = value / p.networkScale;
    const text = scaled > 0 && scaled < 0.01 ? "<0.01" : fmt(scaled, 2);
    return text + p.networkUnit;
  }
  const digits = comparing ? timingDigits(pair[kind === "dashed" ? 1 : 0]) : msDigits;
  return (unit === " score" ? fmt(value, 3) : timingOrMetric(value, unit, digits)) + unit;
}
function totalLabel(side) {
  return comparing ? side + " · Total" : "Total";
}
// Use simultaneous readings on each run's original time grid. The comparison
// overlay is resampled and may have smoothed out a short peak.
function stackFooter(p) {
  const groups = new Map();
  p.series.forEach((line, i) => {
    if (p.hidden.has(i)) return;
    const side = stackGroup(line[4]);
    if (!groups.has(side)) groups.set(side, { i, values: [], weights: line[6]?.weights ?? widths });
    const { values } = groups.get(side);
    (line[6]?.source ?? line[2]).forEach((value, j) => {
      if (Number.isFinite(value)) values[j] = (values[j] ?? 0) + value;
    });
  });
  return [...groups]
    .sort(([a], [b]) => a.localeCompare(b))
    .map(
      ([side, { i, values, weights }]) =>
        "<tr><td>" +
        totalLabel(side) +
        "</td>" +
        summaryStats(values, weights)
          .map((v) => "<td>" + esc(legendValue(p, i, v)) + "</td>")
          .join("") +
        "</tr>",
    )
    .join("");
}
function statsLegend(p, type) {
  const host = p.el.querySelector(".legend");
  const cols = type === "time" ? ["Min", "Avg", "Max"] : ["Avg", "Max"];
  const label =
    type === "time" || type === "rate"
      ? p.el.closest("#transactions")
        ? "Transaction"
        : "Sampler"
      : "Series";
  const records = p.series.map(([name, color, data, , kind, stats], i) => ({
    i,
    kind,
    values: [name, ...(stats ?? summaryStats(data))],
    color,
  }));
  const render = sortableLegend(
    host,
    label,
    cols,
    records,
    (i, n) => legendValue(p, i, n),
    (i) => !p.hidden.has(i),
    (i, shift) => {
      selectSeries(p, i, shift);
      draw(p);
    },
  );
  if (p.el.querySelector(".stack-toggle")) {
    const footer = host.querySelector("table").createTFoot();
    p.refreshTotals = () => {
      footer.innerHTML = p.stacked ? stackFooter(p) : "";
    };
  }
  if (p.unit === " Bytes/s") p.refreshUnits = render;
  render();
}
function sortableLegend(host, label, cols, records, format, active, select) {
  host.classList.add("stats-legend");
  host.title = "Click to isolate or restore. Shift-click to toggle.";
  host.innerHTML = "<table><thead><tr></tr></thead><tbody></tbody></table>";
  const head = host.querySelector("tr"),
    body = host.querySelector("tbody");
  let order = comparing ? 0 : Math.max(1, cols.indexOf("Avg") + 1),
    dir = comparing ? 1 : -1;
  function render() {
    head.innerHTML = [label, ...cols]
      .map((l, i) => "<th><button>" + l + (order === i ? (dir === 1 ? " ↑" : " ↓") : "") + "</button></th>")
      .join("");
    head.querySelectorAll("button").forEach(
      (b, i) =>
        (b.onclick = () => {
          dir = order === i ? -dir : i ? -1 : 1;
          order = i;
          render();
        }),
    );
    records.sort((a, b) => {
      const x = a.values[order],
        y = b.values[order];
      if (x == null || y == null) return Number(x == null) - Number(y == null);
      return dir * (order ? x - y : x.localeCompare(y));
    });
    body.innerHTML = records
      .map(
        ({ values, color, i, kind }) =>
          '<tr><td><button class="' +
          (comparing ? "comparison-line " + kind : "") +
          '" aria-pressed="' +
          active(i) +
          '"><span class="swatch" style="background:' +
          (color.startsWith("#") || color.startsWith("hsl") ? color : "var(--" + color + ")") +
          '"></span>' +
          esc(values[0]) +
          "</button></td>" +
          values
            .slice(1)
            .map((n, column) => "<td>" + esc(format(i, n, column)) + "</td>")
            .join("") +
          "</tr>",
      )
      .join("");
    body.querySelectorAll("tr").forEach(
      (row, j) =>
        (row.onclick = (event) => {
          const i = records[j].i;
          select(i, event.shiftKey);
          body
            .querySelectorAll("button")
            .forEach((b, k) => b.setAttribute("aria-pressed", active(records[k].i)));
        }),
    );
  }
  return render;
}
function graphs(id, kind, title) {
  const counts = new Map();
  for (const t of ticks)
    for (const [idx, n] of t.rows) {
      if (group(...series[idx]) === kind) counts.set(idx, (counts.get(idx) ?? 0) + n);
    }
  if (!counts.size) return;
  const ids = [...counts.keys()].sort((a, b) => counts.get(b) - counts.get(a));
  const rows = kind === "transactions" ? finalStatistics.transactions : finalStatistics.requests;
  const stats = new Map(rows.map((r) => [key(r.name, r.parent), r]));
  const score = kind === "score",
    unit = score ? " score" : " ms";
  const paired = kind === "requests" || kind === "transactions";
  // ECharts parses colors again on hover and requires comma-separated HSL.
  const colors = new Map(
    ids.map((idx, i) => [idx, palette[i] ?? "hsl(" + ((i * 137.508) % 360) + ",64%,64%)"]),
  );
  function select(indices) {
    const tracked = new Map(indices.map((idx) => [idx, []]));
    for (const [i, t] of ticks.entries())
      for (const row of t.rows) {
        const values = tracked.get(row[0]);
        if (values) values[i] = row;
      }
    return [...tracked].map(([idx, points]) => {
      const [, name, parent] = series[idx];
      const label = parent && !name.startsWith(parent + " › ") ? parent + " › " + name : name;
      const mean = ticks.map((_, i) => (points[i]?.[3] == null ? null : points[i][3] / (score ? 1000 : 1)));
      const perSecond = paired ? ticks.map((_, i) => rate(points[i]?.[1] ?? 0, i)) : [];
      const stat = stats.get(key(name, parent));
      const timing = [stat?.min, stat?.avg, stat?.max].map((n) =>
        n == null ? null : n / (score ? 1000 : 1),
      );
      const rates = [
        run.seconds > 0 ? counts.get(idx) / run.seconds : null,
        perSecond.reduce((max, v) => Math.max(max, v ?? 0), 0),
      ];
      return { label, color: colors.get(idx), mean, perSecond, timing, rates };
    });
  }
  let all = false,
    focused = null;
  const defaults = () => select(all ? ids : ids.slice(0, 50));
  const initial = defaults();
  const specs = [
    [
      title,
      (t) => [t.label, t.color, t.mean, unit, null, paired ? t.timing : t.timing.slice(1)],
      unit,
      paired ? "time" : null,
    ],
  ];
  if (paired)
    specs.push([
      (kind === "requests" ? "Requests" : "Transactions") + " per second",
      (t) => [t.label, t.color, t.perSecond, kind === "requests" ? " req/s" : " tx/s", null, t.rates],
      "",
      "rate",
    ]);
  const views = specs.map(([caption, line, unit, type]) => {
    const { el, traces } = plot(id, caption, initial.map(line), unit, false, type);
    const controls = el.querySelector(".controls");
    const reset = document.createElement("button"),
      toggle = document.createElement("button");
    reset.textContent = "Reset series";
    reset.className = toggle.className = "restore";
    reset.hidden = true;
    reset.onclick = () => focus(null);
    toggle.textContent = "Show all (" + ids.length + ")";
    toggle.hidden = ids.length <= 50;
    toggle.onclick = () => {
      all = !all;
      focus(null);
    };
    controls.prepend(reset, toggle);
    return {
      el,
      show(data) {
        reset.hidden = focused == null;
        toggle.hidden = ids.length <= 50 || focused != null;
        toggle.textContent = all ? "Top 50" : "Show all (" + ids.length + ")";
        traces(data.map(line));
      },
    };
  });
  function focus(idx) {
    focused = idx === focused ? null : idx;
    const data = focused == null ? defaults() : select([focused]);
    views.forEach((v) => v.show(data));
    if (focused != null) views[0].el.scrollIntoView();
  }
  return new Map(ids.map((idx) => [key(series[idx][1], series[idx][2]), () => focus(idx)]));
}
const memoryFields = [
  ["Load generator", "generator_rss_bytes"],
  ["Studio", "controller_rss_bytes"],
  ["Browsers (PSS)", "browser_pss_bytes"],
  ["Browsers (footprint)", "browser_footprint_bytes"],
  ["Browsers (RSS)", "browser_rss_bytes"],
];
function resourceGraphs() {
  const sources = new Map();
  for (const t of ticks) {
    for (const [field, value] of Object.entries(t.resources ?? {})) {
      if (field.endsWith(":cpu_capacity")) sources.set(field.slice(0, -":cpu_capacity".length), value);
    }
  }
  const ids = [...sources.keys()].sort();
  const byGenerator = (fields) => ids.flatMap(id => fields.map(([label, field]) =>
    [id + (label ? " · " + label : ""), id + ":" + field, field.endsWith("cpu_percent") ? sources.get(id) : undefined]));
  function gauges(id, title, unit, divisor, keys) {
    const lines = keys
      .map(([label, field, capacity], i) => [
        label,
        palette[i] ?? "hsl(" + ((i * 137.508) % 360) + ",64%,64%)",
        ticks.map((t) => (t.resources[field] == null ? null : t.resources[field] / (capacity || divisor))),
        unit,
      ])
      .filter((line) => line[2].some(Number.isFinite));
    plot(id, title, lines, unit);
  }
  gauges("browser", "Browser CPU Usage · per core", "%", 1, [["Browsers", "browser_cpu_percent"]]);
  gauges("browser", "Browser Memory Usage", " MiB", 1048576, [
    ["PSS", "browser_pss_bytes"],
    ["Footprint", "browser_footprint_bytes"],
    ["RSS", "browser_rss_bytes"],
  ]);
  gauges("browser", "Browser Processes", " processes", 1, [["Processes", "browser_processes"]]);
  gauges(
    "resources",
    run.logicalCpus || ids.length ? "CPU Usage · system" : "CPU Usage · per core (system size unknown)",
    "%",
    run.logicalCpus || 1,
    [
      ["Load generator", "generator_cpu_percent"],
      ["Studio", "controller_cpu_percent"],
      ["Browsers", "browser_cpu_percent"],
      ...byGenerator([["", "generator_cpu_percent"], ["Browsers", "browser_cpu_percent"]]),
    ],
  );
  // Host percentages already cover all CPUs, independent of generator capacity.
  const hostFields = [["Total", "host_cpu_percent"], ["User", "host_user_cpu_percent"], ["System (kernel)", "host_system_cpu_percent"]];
  gauges("resources", "Host CPU Usage", "%", 1, ids.length
    ? ids.flatMap(id => hostFields.map(([label, field]) => [id + " · " + label, id + ":" + field]))
    : hostFields);
  gauges("resources", "Memory Usage", " MiB", 1048576, [
    ...memoryFields,
    ...byGenerator([["", "generator_rss_bytes"], ...memoryFields.slice(2)]),
  ]);
  if (ids.length && ticks.some(t=>ids.some(id=>t.resources[id+":generator_sent_bytes_per_second"] != null))) {
    gauges("resources", "Network Throughput", " Bytes/s", 1,
      byGenerator([["Sent","generator_sent_bytes_per_second"], ["Received","generator_received_bytes_per_second"]]));
  } else if (ticks.some((t) => t.sentBytes || t.receivedBytes)) {
    plot(
      "resources",
      "Network Throughput",
      [
        ["Sent", "blue", ticks.map((t, i) => rate(t.sentBytes, i)), " Bytes/s"],
        ["Received", "green", ticks.map((t, i) => rate(t.receivedBytes, i)), " Bytes/s"],
      ],
      " Bytes/s",
    );
  }
}
// The servers are polled on their own times: give each chart interval the readings it overlaps.
function onTimeline({ points, interval }) {
  let j = 0;
  return times.map((end, i) => {
    const start = times[i - 1] ?? 0;
    let total = 0,
      weight = 0;
    while (j < points.length) {
      const [time, value] = points[j];
      const from = Math.max(time - interval * 1.6, points[j - 1]?.[0] ?? -Infinity);
      const overlap = Math.min(time, end) - Math.max(from, start);
      if (overlap > 0) {
        total += value * overlap;
        weight += overlap;
      }
      if (time > end) break;
      j++;
    }
    return weight ? total / weight : null;
  });
}
function serverGraphs(reports) {
  const groups = new Map();
  reports.forEach((r, side) => {
    for (const s of r.servers ?? []) {
      const id = JSON.stringify([s.machine, s.metric]);
      if (!groups.has(id)) groups.set(id, []);
      groups.get(id).push({ ...s, side });
    }
  });
  for (const lines of groups.values()) {
    const { machine, label, unit } = lines[0];
    const peaks = new Map();
    for (const s of lines) peaks.set(s.device, Math.max(s.max, peaks.get(s.device) ?? 0));
    const devices = [...peaks.keys()].sort((a, b) => peaks.get(b) - peaks.get(a));
    const shown = devices.slice(0, 10);
    const name = label[0].toUpperCase() + label.slice(1);
    const suffix = unit === "%" || !unit ? unit : " " + unit;
    // `plot` takes markup, and the names come from the run.
    plot(
      "servers",
      esc(machine + " · " + name + (devices.length > shown.length ? " · Top " + shown.length : "")),
      shown.flatMap((device, i) =>
        lines
          .filter((s) => s.device === device)
          .map((s) => [
            (comparing ? "AB"[s.side] + " · " : "") + (device ?? name),
            palette[i] ?? "hsl(" + ((i * 137.508) % 360) + ",64%,64%)",
            onTimeline(s),
            suffix,
            comparing ? (s.side ? "dashed" : "solid") : null,
            [s.avg, s.max],
          ]),
      ),
      suffix,
    );
  }
}
function errorGraphs() {
  const allRates = [["Failed samples", "red", counter("errors"), " errors/s", "bar"]];
  const perSecond = ticks.some((t) => t.errors) && plot("errors", "Errors per Second", allRates);
  const errors = new Map();
  let total = 0;
  for (const t of ticks)
    for (const [type, n] of Object.entries(t.errorTypes)) {
      errors.set(type, (errors.get(type) ?? 0) + n);
      total += n;
    }
  if (!total) return;
  const records = [...errors]
    .sort((a, b) => b[1] - a[1])
    .map(([type, n], i) => ({
      i,
      values: [type, n, (100 * n) / total],
      color: palette[palette.length - 1 - i] ?? "hsl(" + ((i * 137.508) % 360) + ",64%,64%)",
    }));
  // Keep the entire distribution selectable without allocating a timeline for every type.
  const defaults = records.slice(0, palette.length);
  const selected = new Set();
  function line({ values: [type], color }) {
    return [
      type,
      color,
      ticks.map((t) => (Object.hasOwn(t.errorTypes, type) ? t.errorTypes[type] : 0)),
      " errors",
    ];
  }
  const title = "Errors by Type" + (records.length > defaults.length ? " · Top " + defaults.length : "");
  const byType = plot("errors", title, defaults.map(line), "", false, "errors");
  const reset = document.createElement("button");
  reset.className = "restore";
  reset.textContent = "Clear selection";
  reset.hidden = true;
  byType.el.querySelector(".controls").prepend(reset);
  const host = byType.el.querySelector(".legend");
  const render = sortableLegend(
    host,
    "Error type",
    ["Total", "Share"],
    [...records],
    (_, n, column) => (column ? n.toFixed(2) + "%" : fmt(n)),
    (i) => (selected.size ? selected.has(i) : i < defaults.length),
    (i, shift) => {
      const remove = selected.has(i) && (shift || selected.size === 1);
      if (!shift) selected.clear();
      if (remove) selected.delete(i);
      else selected.add(i);
      refresh();
    },
  );
  render();
  host.querySelector("table").createTFoot().innerHTML =
    "<tr><td>All categorized errors</td><td>" + fmt(total) + "</td><td>100.00%</td></tr>";
  reset.onclick = () => {
    selected.clear();
    refresh();
    render();
  };
  function refresh() {
    reset.hidden = !selected.size;
    const caption = selected.size ? "Errors by Type · " + selected.size + " selected" : title;
    byType.el.querySelector("h2").textContent = caption;
    byType.el.querySelector(".graph").setAttribute("aria-label", caption + ". Drag to zoom all charts.");
    const lines = selected.size ? [...selected].map((i) => line(records[i])) : defaults.map(line);
    byType.traces(lines);
    if (!perSecond) return;
    if (!selected.size) return perSecond.traces(allRates);
    const rates = ticks.map((_, i) =>
      rate(
        lines.reduce((sum, trace) => sum + trace[2][i], 0),
        i,
      ),
    );
    perSecond.traces([["Selected errors", "red", rates, " errors/s", "bar"]]);
  }
}

// Tables always show full-run saved statistics, never percentiles reconstructed
// from timeline averages. Zoom only changes the graphs.
const children = new Map();
for (const row of finalStatistics.requests) {
  if (row.parent == null || custom.has(key(row.name, row.parent))) continue;
  if (!children.has(row.parent)) children.set(row.parent, []);
  children.get(row.parent).push(row);
}
const tableRenderers = [];
function table(id, kind, label, selectors) {
  const rows =
    kind === "transactions"
      ? finalStatistics.transactions
      : finalStatistics.requests.filter(
          (r) => group(custom.has(key(r.name, r.parent)) ? "custom" : "request", r.name) === kind,
        );
  if (!rows.length) return;
  const el = document.createElement("section");
  el.innerHTML =
    '<div class="panelHead"><h2>' +
    label +
    ' Statistics</h2><input type="search" aria-label="Filter ' +
    label +
    '" placeholder="Filter by name…"></div><div class="table"><table><thead><tr></tr></thead><tbody></tbody></table></div><div class="page" hidden><button class="btn">Previous</button><span></span><button class="btn">Next</button></div>';
  $("#" + id).append(el);
  const q = el.querySelector("input"),
    body = el.querySelector("tbody"),
    head = el.querySelector("thead tr"),
    pages = el.querySelector(".page");
  const cols = ["name", "count", "avg", "p50", "p95", "p99", "errors", "rate"];
  const labels = [
    label,
    "Count",
    kind === "score" ? "Avg. score" : "Avg. (ms)",
    "P50",
    "P95",
    "P99",
    "Errors",
    "Error rate",
  ];
  const open = new Set();
  let sort = null,
    dir = 1,
    page = 0;
  function value(r, k) {
    if (k === "rate") return r.count ? (100 * r.errors) / r.count : null;
    if (kind === "score" && ["avg", "p50", "p95", "p99"].includes(k) && r[k] != null) return r[k] / 1000;
    return r[k];
  }
  function cells(r) {
    return cols
      .slice(1)
      .map((k) => {
        const n = value(r, k);
        const timing = kind !== "score" && ["avg", "p50", "p95", "p99"].includes(k);
        if (k === "rate" && n != null) return "<td>" + n.toFixed(2) + "%</td>";
        return "<td>" + fmt(n, timing ? msDigits : 3) + "</td>";
      })
      .join("");
  }
  function render(print = false) {
    head.innerHTML = labels
      .map(
        (l, i) => "<th><button>" + l + (sort === cols[i] ? (dir === 1 ? " ↑" : " ↓") : "") + "</button></th>",
      )
      .join("");
    head.querySelectorAll("button").forEach(
      (b, i) =>
        (b.onclick = () => {
          dir = sort === cols[i] ? -dir : i === 0 ? 1 : -1;
          sort = cols[i];
          page = 0;
          render();
        }),
    );
    const search = q.value.toLowerCase();
    let list = rows.filter(
      (r) => r.name.toLowerCase().includes(search) || r.parent?.toLowerCase().includes(search),
    );
    if (sort)
      list.sort((a, b) => {
        const x = value(a, sort),
          y = value(b, sort);
        if (x == null || y == null) return Number(x == null) - Number(y == null);
        return dir * (sort === "name" ? x.localeCompare(y) : x - y);
      });
    const size = 50;
    pages.hidden = list.length <= size;
    pages.firstElementChild.disabled = page === 0;
    pages.lastElementChild.disabled = (page + 1) * size >= list.length;
    pages.querySelector("span").textContent = "Page " + (page + 1) + " of " + Math.ceil(list.length / size);
    if (!print) list = list.slice(page * size, (page + 1) * size);
    body.innerHTML =
      list
        .map((row, i) => {
          const nested = kind === "transactions" ? children.get(row.name) : null;
          const content = esc(row.name) + (row.parent ? "<small>" + esc(row.parent) + "</small>" : "");
          const name = nested
            ? '<button class="expand" data-index="' +
              i +
              '" aria-expanded="' +
              open.has(row) +
              '">' +
              icon("next") +
              "</button>" +
              content
            : content;
          const detail =
            nested && open.has(row)
              ? nested
                  .map(
                    (child) => '<tr class="detail"><td>' + esc(child.name) + "</td>" + cells(child) + "</tr>",
                  )
                  .join("")
              : "";
          const drill = selectors?.has(key(row.name, row.parent))
            ? ' class="drill" tabindex="0" data-index="' + i + '" title="Filter charts to this series"'
            : "";
          return "<tr" + drill + "><td>" + name + "</td>" + cells(row) + "</tr>" + detail;
        })
        .join("") || '<tr><td colspan="8">No matching results</td></tr>';
    body.querySelectorAll(".drill").forEach((tr) => {
      const row = list[+tr.dataset.index];
      const focus = selectors.get(key(row.name, row.parent));
      tr.onclick = (e) => {
        if (!e.target.closest("button")) focus();
      };
      tr.onkeydown = (e) => {
        if (e.target === tr && ["Enter", " "].includes(e.key)) {
          e.preventDefault();
          focus();
        }
      };
    });
    body.querySelectorAll(".expand").forEach(
      (b) =>
        (b.onclick = () => {
          const row = list[+b.dataset.index];
          if (open.has(row)) open.delete(row);
          else open.add(row);
          render();
        }),
    );
  }
  pages.firstElementChild.onclick = () => {
    page--;
    render();
  };
  pages.lastElementChild.onclick = () => {
    page++;
    render();
  };
  q.oninput = () => {
    page = 0;
    render();
  };
  tableRenderers.push(render);
  render();
}
function navigation() {
  const groups = [
    [
      "Report",
      ["test-summary", "Test summary", "info"],
      ["overview", "Overview", "overview"],
      ["performance", "Performance", "pulse"],
      ["metric-tags", "Metric tags", "bars"],
      ["thresholds", "Thresholds", "thresholds"],
    ],
    [
      "Analysis",
      ["requests", "Requests", "request"],
      ["transactions", "Transactions", "transactions"],
      ["browser", "Browser", "browser"],
      ["custom", "Custom metrics", "bars"],
      ["errors", "Errors", "error"],
    ],
    [
      "System",
      ["servers", "Servers", "bars"],
      ["resources", "Load Generator", "resources"],
      ["details", "Test Details", "info"],
      ["scenario", "Scenario Settings", "layers"],
    ],
  ];
  $("nav").innerHTML = groups
    .map(([group, ...sections]) => {
      const links = sections
        .filter(([id]) => {
          const el = $("#" + id);
          return !el.hidden && el.childElementCount;
        })
        .map(
          ([id, label, i]) =>
            '<a href="#' +
            id +
            '">' +
            icon(i) +
            label +
            (id === "thresholds" && failed ? '<span class="count">' + failed + "</span>" : "") +
            "</a>",
        )
        .join("");
      return links ? "<small>" + group + "</small>" + links : "";
    })
    .join("");
  const links = $$("nav a");
  function mark() {
    let a = links.filter((a) => $(a.hash).getBoundingClientRect().top <= 102).pop() || links[0];
    if (innerHeight + scrollY >= document.body.scrollHeight - 4)
      a =
        links.find((l) => l.hash === location.hash && $(l.hash).getBoundingClientRect().top > 0) ||
        links.at(-1);
    links.forEach((l) => l.classList.toggle("active", l === a));
  }
  addEventListener("hashchange", mark);
  addEventListener("scroll", mark);
  $("#mobile").onclick = () => $("aside").classList.toggle("open");
  $("nav").onclick = () => $("aside").classList.remove("open");
  mark();
}
function scenarioTable() {
  const rows = [
    ["Test", run.test],
    ["Metrics precision", run.metricsPrecision],
  ];
  if (scenario)
    rows.push(
      ["Profile", scenario.profile ?? "Default"],
      ["Duration limit", duration(scenario.durationSeconds)],
      ["User limit", scenario.maxUsers],
      ["Order", scenario.sequence ? "Sequential" : "Concurrent"],
      ["Setup", scenario.setup.join(", ")],
      ["Teardown", scenario.teardown.join(", ")],
    );
  const table =
    "<table>" +
    rows
      .filter(([, v]) => v)
      .map(([k, v]) => "<tr><td>" + k + "</td><td>" + esc(v) + "</td></tr>")
      .join("") +
    "</table>";
  $("#scenario .table").innerHTML =
    table +
    (!scenario
      ? '<p class="sub">Workload settings were not recorded for this run.</p>'
      : "<table><thead><tr><th>Workload</th><th>Type</th><th>Model</th><th>Load</th><th>Pacing</th><th>User limit</th><th>New user per iteration</th></tr></thead><tbody>" +
        scenario.workloads
          .map(
            (w) =>
              "<tr><td>" +
              esc(w.name) +
              (w.name === w.flow ? "" : "<small>" + esc(w.flow) + "</small>") +
              "</td><td>" +
              (w.browser ? "Browser" : "HTTP") +
              "</td><td>" +
              (w.open ? "Open" : "Closed") +
              "</td><td>" +
              esc(w.load) +
              "</td><td>" +
              esc(w.pacing) +
              "</td><td>" +
              fmt(w.maxUsers) +
              "</td><td>" +
              (w.newUserEachIteration ? "Yes" : "No") +
              "</td></tr>",
          )
          .join("") +
        "</tbody></table>");
}
for (const panel of $$(".written-summary")) {
  const index = Number(panel.dataset.side);
  if (pair && !comparing && index !== side) {
    panel.remove();
    continue;
  }
  const source = pair ? pair[index].run : run;
  const label = comparing ? (index ? "B · " : "A · ") : "";
  panel.querySelector("h2").textContent = "Test summary · " + label + (source.name || source.test || source.id);
}
if (comparing) comparisonView(pair);
else {
  summary();
  scenarioTable();
  if (report.generators?.length) {
    const panel = document.createElement("section");
    const title = document.createElement("h3");
    title.textContent = report.generators.some(g=>g.lost) ? "Load generators · Degraded" : "Load generators";
    const filter = document.createElement("select");
    filter.setAttribute("aria-label","Filter generator statistics");
    const data = document.createElement("table");
    const machines = report.generators;
    const groups = [["All generators", machines]];
    for (const location of new Set(machines.map(g=>g.location).filter(Boolean)))
      groups.push(["Location · "+location, machines.filter(g=>g.location===location)]);
    for (const g of machines) groups.push(["Generator · "+g.id,[g]]);
    groups.forEach(([name],i)=>filter.add(new Option(name,String(i))));
    filter.onchange = () => {
      const selected=groups[filter.selectedIndex][1];
      data.innerHTML="<thead><tr><th>Generator</th><th>Location</th><th>Requests</th><th>Errors</th></tr></thead>";
      const row = cells => {
        const tr=data.insertRow();
        for(const value of cells) tr.insertCell().textContent=value;
      };
      for(const g of selected) row([g.id+(g.lost?" (lost)":""),g.location||"—",g.requests,g.errors]);
      row(["Selected total","",selected.reduce((sum,g)=>sum+g.requests,0),selected.reduce((sum,g)=>sum+g.errors,0)]);
    };
    filter.onchange();
    panel.append(title,filter,data);
    pickList(filter);
    $("#overview").append(panel);
  }
  thresholdTable();
  aggregateGraphs();
  for (const [id, kind, title, label] of [
    ["requests", "requests", "Request Response Times", "Request"],
    ["transactions", "transactions", "Transaction Response Times", "Transaction"],
    ["browser", "action", "Browser Action Duration", "Action"],
    ["browser", "page", "Page Timings", "Page metric"],
    ["browser", "score", "Cumulative Layout Shift", "CLS"],
    ["custom", "custom", "Custom Timings", "Custom metric"],
  ]) {
    const selectors = graphs(id, kind, title);
    table(id, kind, label, selectors);
  }
  serverGraphs([report]);
  resourceGraphs();
  errorGraphs();
}
mountTagExplorer($("#metric-tags"), (comparing ? pair : [report]).map(r=>r.tagBreakdown));
navigation();
function theme(light) {
  document.documentElement.dataset.theme = light ? "light" : "dark";
  $("#theme").innerHTML = icon(light ? "moon" : "sun");
  $("#theme").title = "Switch to " + (light ? "dark" : "light") + " mode";
  update();
}
const isLight = () => document.documentElement.dataset.theme === "light";
$("#theme").onclick = () => theme(!isLight());
let prior;
window.onbeforeprint = () => {
  prior = isLight();
  if (expanded) enlarge(expanded);
  theme(true);
  tableRenderers.forEach((render) => render(true));
  charts.forEach((p) => p.c.resize());
};
window.onafterprint = () => {
  theme(prior);
  tableRenderers.forEach((render) => render(false));
  charts.forEach((p) => p.c.resize());
};
$("#print").onclick = () => window.print();
document.fonts.ready.then(update);
