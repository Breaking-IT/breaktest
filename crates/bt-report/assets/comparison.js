"use strict";
// Keep the two original reports intact. Only the overlay charts use a common
// elapsed-time grid, weighting source buckets by their overlap with each interval.
function comparisonGrid(pair) {
  const end = Math.max(...pair.map((r) => r.ticks.at(-1)?.seconds ?? 0));
  const step = Math.max(end / 10000, ...pair.map((r) => r.intervalSeconds));
  const count = Math.ceil(end / step);
  return Array.from({ length: count }, (_, i) => ({ seconds: Math.min(end, (i + 1) * step) }));
}
function comparisonView(pair) {
  const [a, b] = pair;
  const tags = ["A", "B"];
  class Change {
    constructor(x, y, higherBetter) {
      this.text = "—";
      if (!Number.isFinite(x) || !Number.isFinite(y)) return;
      if (x === y) {
        this.text = "0%";
        return;
      }
      if (!x) {
        this.note = "Percentage change is undefined from a zero baseline";
        return;
      }
      const pct = ((y - x) * 100) / x;
      this.text = (pct > 0 ? "+" : "−") + (Math.abs(pct) < 0.01 ? "<0.01" : fmt(Math.abs(pct), 2)) + "%";
      // A difference that rounds to nothing is neither better nor worse.
      if (higherBetter != null && Math.abs(pct) >= 0.01) {
        this.tone = pct > 0 === higherBetter ? "green" : "red";
        this.strength = Math.min(Math.abs(pct) / 25, 1);
      }
    }
  }
  function cell(v) {
    if (v?.html) return '<td class="' + (v.tone ?? "") + '">' + v.html + "</td>";
    if (!(v instanceof Change)) return "<td>" + esc(v) + "</td>";
    const style = v.tone ? ' style="--tone:var(--' + v.tone + ");--shade:" + v.strength * 24 + '%"' : "";
    return (
      '<td class="change"' +
      style +
      (v.note ? ' title="' + esc(v.note) + '"' : "") +
      ">" +
      esc(v.text) +
      "</td>"
    );
  }
  function matrix(id, title, headers, rows) {
    const target = $("#" + id);
    target.className = "group";
    target.replaceChildren();
    const section = document.createElement("section");
    section.innerHTML =
      '<div class="panelHead"><h2>' +
      title +
      '</h2></div><div class="table"><table><thead><tr>' +
      headers.map((h) => "<th>" + h + "</th>").join("") +
      "</tr></thead><tbody>" +
      rows.map((row) => "<tr>" + row.map(cell).join("") + "</tr>").join("") +
      "</tbody></table></div>";
    target.append(section);
    return section;
  }
  $("#time").hidden = true;
  document.title = "BreakTest · " + a.run.name + " vs " + b.run.name;
  const metrics = [
    ["Duration (s)", (r) => r.run.seconds],
    ["Peak VUs", (r) => r.run.maxVus],
    ["Samples", (r) => r.totals.requests.count, true],
    ["Errors", (r) => r.totals.requests.errors, false],
    [
      "Error rate (%)",
      (r) => (r.totals.requests.count ? (100 * r.totals.requests.errors) / r.totals.requests.count : null),
      false,
    ],
    ["Samples/s", (r) => (r.run.seconds ? r.totals.requests.count / r.run.seconds : null), true],
    ...["avg", "p50", "p95", "p99", "max"].map((k) => [
      k.toUpperCase() + " (ms)",
      (r) => r.totals.requests[k],
      false,
    ]),
    ["Transactions", (r) => r.totals.transactions.count, true],
  ];
  matrix(
    "overview",
    "Run comparison",
    ["Metric", "A · Baseline", "B · Comparison", "Change (%)"],
    [
      ["Run", a.run.name, b.run.name, ""],
      [
        "Started",
        ...pair.map((r, i) =>
          r.run.startedMs == null
            ? "—"
            : startedText(r.run.startedMs, payload[1][i]),
        ),
        "",
      ],
      ["Execution", a.run.status, b.run.status, ""],
      [
        "Thresholds",
        ...pair.map((r) =>
          r.thresholds.length
            ? r.thresholds.filter((t) => t.passed).length + " of " + r.thresholds.length + " passed" + warmupNote(r.run)
            : "No thresholds",
        ),
        "",
      ],
      ...metrics.map(([name, get, direction]) => [
        name,
        ...pair.map((r) => fmt(get(r), name.endsWith("(ms)") ? timingDigits(r) : 2)),
        new Change(get(a), get(b), direction),
      ]),
    ],
  );
  const settings = pair.map(r => ({ ...r.run, scenario: r.scenario }));
  const warnings = comparisonWarnings(settings[0], settings[1]);
  if (warnings.length) {
    const details = document.createElement("details");
    details.open = true;
    details.innerHTML =
      '<summary style="cursor:pointer">⚠ Check comparison settings (' + warnings.length + ')</summary>' +
      '<p>These settings differ or were unavailable. Check whether the differences were intentional.</p>' +
      '<div class="table"><table><thead><tr><th>Setting</th><th>A · Baseline</th><th>B · Comparison</th></tr></thead><tbody>' +
      warnings.map(row => "<tr>" + row.map(value => "<td>" + esc(value) + "</td>").join("") + "</tr>").join("") +
      "</tbody></table></div>";
    $("#overview section").append(details);
  }
  const rules = pair.flatMap((r, i) =>
    r.thresholds.map((t) => {
      const { label, unit, scope } = thresholdText(t);
      return [
        tags[i],
        { html: verdict(t) },
        { html: esc(scope) + (t.name ? "<small>" + esc(t.scope) + "</small>" : "") },
        label,
        (t.condition ?? "<=") + " " + t.limit + unit,
        {
          html: esc(observedValue(t, r)) + (t.observed == null ? "" : unit) + sampleNote(t),
          tone: t.passed ? "good" : "bad",
        },
      ];
    }),
  );
  matrix(
    "thresholds",
    "Thresholds",
    ["Run", "Result", "Scope", "Metric", "Expected", "Observed"],
    rules.length ? rules : [["No thresholds"]],
  ).classList.add("comparison-rules");
  for (const id of ["requests", "transactions"]) {
    const rows = new Map();
    pair.forEach((r, i) =>
      r.finalStatistics[id].forEach((row) => {
        const k = key(row.name, row.parent);
        if (!rows.has(k)) rows.set(k, [null, null]);
        rows.get(k)[i] = row;
      }),
    );
    if (!rows.size) continue;
    const entries = [...rows.entries()];
    const fields = ["count", "errors", "avg", "p95"];
    const section = matrix(
      id,
      id === "requests" ? "Request and custom samples" : "Transactions",
      ["Name", ...["Count", "Errors", "Avg (ms)", "P95 (ms)"].flatMap((m) => [m + " A", m + " B", "Diff %"])],
      entries.map(([, [x, y]]) => {
        const r = x ?? y;
        return [
          [r.parent, r.name].filter(Boolean).join(" › "),
          ...fields.flatMap((k) => [
            fmt(x?.[k], timingDigits(a)),
            fmt(y?.[k], timingDigits(b)),
            new Change(x?.[k], y?.[k], k === "count"),
          ]),
        ];
      }),
    );
    section.classList.add("comparison-table");
    if (!times.length) continue;
    // The series dictionary is local to each run. Include the parent so requests
    // of the same name in different transactions stay separate.
    const dictionaries = pair.map((r) => {
      const index = new Map();
      r.series.forEach(([kind, name, parent], i) => {
        if (kind !== "message" && (kind === "transaction") === (id === "transactions")) index.set(key(name, parent), i);
      });
      return index;
    });
    let selected, views;
    const clear = document.createElement("button");
    clear.className = "btn";
    clear.textContent = "Clear selection";
    clear.hidden = true;
    section.querySelector(".panelHead").append(clear);
    const group = $("#" + id);
    clear.onclick = () => {
      selected?.removeAttribute("aria-selected");
      selected = null;
      clear.hidden = true;
      group.querySelector(".pair").hidden = true;
    };
    section.querySelectorAll("tbody tr").forEach((row, i) => {
      const [k] = entries[i];
      const ids = dictionaries.map((d) => d.get(k));
      if (ids.every((idx) => idx == null)) return;
      row.className = "drill";
      row.tabIndex = 0;
      row.title = "Compare response time and rate";
      row.onkeydown = (e) => {
        if (e.key === "Enter" || e.key === " ") {
          e.preventDefault();
          row.click();
        }
      };
      row.onclick = () => {
        if (row === selected) {
          clear.click();
          return;
        }
        selected?.removeAttribute("aria-selected");
        selected = row;
        selected.setAttribute("aria-selected", "true");
        clear.hidden = false;
        const name = row.cells[0].textContent;
        const rate = id === "requests" ? "Samples per second" : "Transactions per second";
        const config = [
          ["Average time", " ms"],
          [rate, id === "requests" ? " samples/s" : " tx/s"],
        ];
        if (views) group.querySelector(".pair").hidden = false;
        views = config.map(([title, unit], m) => {
          const lines = pair.flatMap((r, side) => {
            const idx = ids[side];
            if (idx == null) return [];
            const data = resample(r, (t, prev, width) => {
              const point = t.rows.find((v) => v[0] === idx);
              if (m === 1) return (point?.[1] ?? 0) / width;
              return point ? [point[3], point[1]] : null;
            });
            const rowStats = entries[i][1][side];
            if (rowStats && m === 0) data.stats = [rowStats.avg, rowStats.max];
            if (rowStats && m === 1 && r.run.seconds > 0) data.stats[0] = rowStats.count / r.run.seconds;
            return [trace(side, data, unit)];
          });
          let v = views?.[m];
          if (v) v.traces(lines);
          else v = plot(id, title, lines, unit);
          const label = title + " · " + name;
          v.el.querySelector("h2").textContent = label;
          v.el.querySelector(".graph").setAttribute("aria-label", label);
          return v;
        });
        group.prepend(group.querySelector(".pair"));
        group.scrollIntoView();
      };
    });
  }
  function trace(side, { data, stats }, unit) {
    return [tags[side] + " · " + pair[side].run.name, "blue", data, unit, side ? "dashed" : "solid", stats];
  }
  // Split boundary buckets proportionally. Rates and gauges use elapsed
  // seconds as their weight, response times use the number of samples.
  function resample(r, read) {
    let j = 0;
    // Keep original interval peaks even when the shared grid is coarser.
    const weights = [];
    const source = r.ticks.map((t, i) => {
      const prev = r.ticks[i - 1];
      const width = t.seconds - (prev?.seconds ?? 0);
      const result = width > 0 ? read(t, prev, width, r) : null;
      const [value, n] = Array.isArray(result) ? result : [result, width];
      weights.push(n);
      return value;
    });
    const data = times.map((end, i) => {
      const start = times[i - 1] ?? 0;
      let total = 0,
        weight = 0;
      while (j < r.ticks.length) {
        const t = r.ticks[j],
          prev = r.ticks[j - 1];
        const from = prev?.seconds ?? 0;
        const overlap = Math.min(t.seconds, end) - Math.max(start, from);
        if (overlap > 0) {
          const width = t.seconds - from;
          const value = source[j],
            n = weights[j];
          if (Number.isFinite(value)) {
            const w = (n * overlap) / width;
            total += value * w;
            weight += w;
          }
        }
        if (t.seconds > end) break;
        j++;
      }
      return weight ? total / weight : null;
    });
    return { data, source, weights, stats: summaryStats(source, weights) };
  }
  function overlay(id, title, unit, read) {
    const lines = pair
      .map((r, i) => {
        const data = resample(r, read);
        return trace(i, data, unit);
      })
      .filter((l) => l[2].some(Number.isFinite));
    plot(id, title, lines, unit);
  }
  overlay("performance", "Virtual Users Over Time", " VUs", (t) => t.users);
  overlay("performance", "Requests per second", " req/s", (t, p, w) => (t.requests - (p?.requests ?? 0)) / w);
  for (const kind of ["request", "transaction"])
    overlay(
      "performance",
      kind === "request" ? "Average request time" : "Average transaction time",
      " ms",
      (t, p, w, r) => {
        let total = 0,
          count = 0;
        for (const [idx, n, , avg] of t.rows)
          if (r.series[idx][0] === kind && avg != null) {
            total += n * avg;
            count += n;
          }
        return count ? [total / count, count] : null;
      },
    );
  overlay("errors", "Errors per second", " errors/s", (t, p, w) => (t.errors - (p?.errors ?? 0)) / w);
  const servers = new Map();
  pair.forEach((r, side) => {
    for (const s of r.servers ?? []) {
      const id = JSON.stringify([s.machine, s.metric, s.device]);
      if (!servers.has(id)) servers.set(id, []);
      servers.get(id)[side] = s;
    }
  });
  if (servers.size) {
    const section = matrix(
      "servers",
      "Servers",
      ["Metric", ...["Avg", "P95", "Max"].flatMap((m) => [m + " A", m + " B", "Diff %"])],
      [...servers.values()].map(([x, y]) => {
        const { machine, metric, label, device, unit } = x ?? y;
        // Less use is better. More or less traffic can be either.
        const higherBetter = metric.startsWith("network") ? null : false;
        return [
          [machine, label + (unit ? " (" + unit + ")" : ""), device].filter(Boolean).join(" › "),
          ...["avg", "p95", "max"].flatMap((k) => [fmt(x?.[k], 2), fmt(y?.[k], 2), new Change(x?.[k], y?.[k], higherBetter)]),
        ];
      }),
    );
    section.classList.add("comparison-table");
    serverGraphs(pair);
  }
  function resourcePlot(title, unit, metrics) {
    const lines = metrics.flatMap(([label, read], index) =>
      pair.flatMap((r, side) => {
        const samples = resample(r, read);
        const line = trace(side, samples, unit);
        line.push({ source: samples.source, weights: samples.weights });
        if (!line[2].some(Number.isFinite)) return [];
        line[0] = tags[side] + " · " + label;
        line[1] = palette[index % palette.length];
        return [line];
      }),
    );
    plot("resources", title, lines, unit);
  }
  const processes = [
    ["Load generator", "generator"],
    ["Studio", "controller"],
    ["Browsers", "browser"],
  ];
  // Keep the basis consistent when either run predates recorded CPU counts.
  const system = pair.every((r) => r.run.logicalCpus);
  resourcePlot(
    system ? "CPU Usage · system" : "CPU Usage · per core (system size unknown)",
    "%",
    processes.map(([name, k]) => [
      name,
      (t, p, w, r) => {
        const cpu = t.resources[k + "_cpu_percent"];
        return cpu == null ? null : cpu / (system ? r.run.logicalCpus : 1);
      },
    ]),
  );
  const hosts = new Set();
  for (const run of pair) for (const tick of run.ticks) {
    for (const key of Object.keys(tick.resources)) {
      if (key === "host_cpu_percent" || key.endsWith(":host_cpu_percent")) {
        hosts.add(key.slice(0, -"host_cpu_percent".length));
      }
    }
  }
  resourcePlot("Host CPU Usage", "%", [...hosts].sort().flatMap(prefix => {
    const label = prefix ? prefix.slice(0, -1) + " · " : "";
    return [
      [label + "Total", t => t.resources[prefix + "host_cpu_percent"]],
      [label + "User", t => t.resources[prefix + "host_user_cpu_percent"]],
      [label + "System (kernel)", t => t.resources[prefix + "host_system_cpu_percent"]],
    ];
  }));
  if (pair.some((r) => r.ticks.some((t) => t.sentBytes || t.receivedBytes))) {
    resourcePlot("Network Throughput", " Bytes/s", [
      ["Sent", (t, p, w) => t.sentBytes / w],
      ["Received", (t, p, w) => t.receivedBytes / w],
    ]);
  }
  resourcePlot(
    "Memory Usage",
    " MiB",
    memoryFields.map(([name, field]) => [
      name,
      (t) => (t.resources[field] == null ? null : t.resources[field] / 1048576),
    ]),
  );
  matrix(
    "details",
    "Test Details",
    ["Setting", "A", "B"],
    [
      ["Run ID", a.run.id, b.run.id],
      ["Test", a.run.test, b.run.test],
      ["Logical CPUs", a.run.logicalCpus, b.run.logicalCpus],
    ],
  );
  matrix(
    "scenario",
    "Scenario Settings",
    ["Run", "Profile", "Workload", "Load", "Pacing"],
    pair.flatMap((r, i) =>
      r.scenario
        ? r.scenario.workloads.map((w) => [tags[i], r.scenario.profile, w.name, w.load, w.pacing])
        : [[tags[i], "—", "Settings not recorded", "—", "—"]],
    ),
  );
}
