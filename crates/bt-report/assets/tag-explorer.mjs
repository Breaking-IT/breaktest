// Shared by Studio and the offline viewer. Every user label goes through textContent.
function combineTags(data, key, filters) {
  const groups = new Map();
  if (!data || !data.keys.includes(key)) return groups;
  const by = data.keys.indexOf(key);
  const conditions = Array.from(filters, ([k, v]) => [data.keys.indexOf(k), v]);
  const selected = data.sets.map((set) => conditions.every(([i, v]) => i >= 0 && set[i] === v));
  for (const [second, id, count, errors, avg] of data.buckets) {
    if (!selected[id]) continue;
    const label = data.sets[id][by];
    if (!groups.has(label)) groups.set(label, { count: 0, errors: 0, sum: 0, timed: 0, timeline: new Map() });
    const group = groups.get(label);
    if (!group.timeline.has(second)) group.timeline.set(second, { count: 0, errors: 0, sum: 0, timed: 0 });
    for (const row of [group, group.timeline.get(second)]) {
      row.count += count;
      row.errors += errors;
      if (avg != null) {
        row.sum += count * avg;
        row.timed += count;
      }
    }
  }
  return groups;
}

function tagMetric(group, metric) {
  if (!group) return null;
  if (metric === "count") return group.count;
  if (metric === "error") return group.count ? (100 * group.errors) / group.count : null;
  return group.timed ? group.sum / group.timed : null;
}

function tagChange(a, b, metric, limit) {
  if (a == null || b == null) return { text: "—" };
  const delta = b - a;
  const pp = metric === "error";
  if (!pp && !a && b) return { text: "New" };
  const change = pp ? delta : a ? (100 * delta) / a : 0;
  const text = (change > 0 ? "+" : "") + Number(change.toFixed(2)) + (pp ? " pp" : "%");
  return { text, regression: metric !== "count" && delta > 0 && change >= limit };
}

function mountTagExplorer(root, runs) {
  root.replaceChildren();
  const keys = [...new Set(runs.flatMap((r) => r?.keys ?? []))];
  const pair = runs.length === 2;
  root.hidden = !runs.some(Boolean);
  if (root.hidden) return;
  root.classList.add("bt-tags");
  const el = (parent, tag, text, cls) => {
    const node = document.createElement(tag);
    if (text !== undefined) node.textContent = text;
    if (cls) node.className = cls;
    parent.append(node);
    return node;
  };
  const display = (value) => (value == null ? "(missing)" : value === "" ? "(empty)" : value);
  const format = (n, metric) =>
    n == null
      ? "—"
      : n.toLocaleString(undefined, { maximumFractionDigits: 2 }) +
        (metric === "avg" ? " ms" : metric === "error" ? "%" : "");
  const header = el(root, "div", undefined, "bt-tags-row");
  el(header, "h2", "Metric tags");
  el(header, "span", "Full run · Requests and custom samples, including failures", "bt-tags-muted");
  runs.forEach((run, i) => {
    const warn = (msg) => el(root, "p", (pair ? (i ? "B · " : "A · ") : "") + msg, "bt-tags-warning");
    if (!run) return warn("No tag breakdown in this run.");
    if (run.warning) warn(run.warning);
    const large = Object.entries(run.cardinality).filter(([, n]) => n >= 128);
    if (large.length)
      warn(
        "High cardinality · " +
          large.map(([k, n]) => k + " (" + n + " values)").join(", ") +
          ". Move unique identifiers to metadata.",
      );
    const skipped = Object.keys(run.cardinality).filter((k) => !run.keys.includes(k));
    if (skipped.length) warn("Pooled dimensions outside report limits · " + skipped.join(", "));
  });
  if (!keys.length) return;
  const controls = el(root, "div", undefined, "bt-tags-row");
  const filters = new Map();
  let group = keys[0],
    metric = "avg",
    filterKey = group,
    baseline,
    page = 0,
    limit = 10;
  const tools = el(root, "div", undefined, "bt-tags-row");
  const chips = el(root, "div", undefined, "bt-tags-row");
  const status = el(root, "p", "", "bt-tags-muted");
  status.setAttribute("role", "status");
  const content = el(root, "div", undefined, "bt-tags-table");
  const nav = el(root, "div", undefined, "bt-tags-row");
  const action = (parent, text, fn) => {
    const b = el(parent, "button", text);
    b.type = "button";
    b.onclick = fn;
    return b;
  };
  const choice = (parent, title, options, selected, change) => {
    const box = el(parent, "label", title);
    const select = el(box, "select");
    select.setAttribute("aria-label", title);
    for (const [value, name] of options) {
      const o = el(select, "option", name);
      o.selected = value === selected;
    }
    select.onchange = () => change(options[select.selectedIndex][0]);
    return select;
  };
  const labels = keys.map((k) => [k, k]);
  const restart = () => {
    page = 0;
    baseline = undefined;
    render();
  };
  choice(controls, "Group by", labels, group, (v) => {
    group = v;
    restart();
  });
  choice(
    controls,
    "Measure",
    [
      ["avg", "Mean duration"],
      ["error", "Failure rate"],
      ["count", "Samples"],
    ],
    metric,
    (v) => {
      metric = v;
      restart();
    },
  );
  const flag = el(controls, "label");
  const label = el(flag, "span");
  const threshold = el(flag, "input");
  threshold.type = "number";
  threshold.min = "0";
  threshold.step = "any";
  threshold.value = String(limit);
  threshold.onchange = () => {
    if (threshold.value !== "" && threshold.checkValidity()) {
      limit = threshold.valueAsNumber;
      render();
    } else threshold.value = String(limit);
  };
  function render() {
    tools.replaceChildren();
    chips.replaceChildren();
    content.replaceChildren();
    nav.replaceChildren();
    flag.hidden = metric === "count";
    label.textContent = metric === "error" ? "Flag increases ≥ (pp)" : "Flag slower ≥ (%)";
    choice(tools, "Filter tag", labels, filterKey, (k) => {
      filterKey = k;
      render();
    });
    const other = new Map(filters);
    other.delete(filterKey);
    const available = [
      ...new Set(runs.flatMap((run) => [...combineTags(run, filterKey, other).keys()])),
    ].sort();
    choice(
      tools,
      "Value",
      [[undefined, "All values"], ...available.map((k) => [k, display(k)])],
      filters.get(filterKey),
      (v) => {
        if (v === undefined) filters.delete(filterKey);
        else filters.set(filterKey, v);
        restart();
      },
    );
    for (const [k, v] of filters)
      action(chips, k + " = " + display(v) + "  ×", () => {
        filters.delete(k);
        restart();
      });
    if (filters.size)
      action(tools, "Clear filters", () => {
        filters.clear();
        restart();
      });
    const sides = runs.map((run) => combineTags(run, group, filters));
    const values = [...new Set(sides.flatMap((s) => [...s.keys()]))];
    const value = (side, v) => tagMetric(sides[side]?.get(v), metric);
    const compare = pair || baseline !== undefined;
    const reference = (v) => (pair ? value(0, v) : value(0, baseline));
    const current = (v) => value(pair ? 1 : 0, v);
    values.sort((a, b) => (current(b) ?? -Infinity) - (current(a) ?? -Infinity));
    if (!pair)
      choice(
        tools,
        "Compare with",
        [[undefined, "No baseline"], ...values.map((v) => [v, display(v)])],
        baseline,
        (v) => {
          baseline = v;
          render();
        },
      );
    const deltas = values.map((v) => tagChange(reference(v), current(v), metric, limit));
    const regressions = deltas.filter((x) => x.regression).length;
    status.textContent = values.length
      ? values.length +
        (values.length === 1 ? " group" : " groups") +
        (compare && metric !== "count"
          ? " · " + regressions + (regressions === 1 ? " regression" : " regressions")
          : "") +
        (pair ? " · A is baseline · B is comparison" : "") +
        " · Trends show elapsed time within each run"
      : "No samples match these tags.";
    if (!values.length) return;
    const table = el(content, "table");
    const heads = el(el(table, "thead"), "tr");
    for (const title of [
      group,
      ...(compare ? [pair ? "A" : "Baseline", pair ? "B" : "Selected", "Change"] : ["Value"]),
      "Relative size",
      "Trend",
      "Samples",
      "Errors",
    ])
      el(heads, "th", title);
    const tbody = el(table, "tbody");
    const max = Math.max(1, ...values.flatMap((v) => [current(v) ?? 0, compare ? (reference(v) ?? 0) : 0]));
    const bar = (cell, n, base) => {
      if (n == null) return;
      const b = el(cell, "div", undefined, base ? "bt-tags-bar bt-tags-base" : "bt-tags-bar");
      b.style.width = (100 * Math.max(0, n)) / max + "%";
      b.title = format(n, metric);
    };
    const trends = (cell, v) => {
      const points = sides.map((side) =>
        [...(side.get(v)?.timeline ?? [])]
          .map(([time, row]) => [time, tagMetric(row, metric)])
          .filter(([, n]) => n != null),
      );
      const peak = Math.max(1, ...points.flat().map(([, n]) => n));
      const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
      svg.setAttribute("viewBox", "0 0 124 30");
      svg.setAttribute("aria-label", "Trend for " + display(v));
      points.forEach((line, i) => {
        if (!line.length) return;
        const end = runs[i].buckets.at(-1)?.[0] ?? 0;
        const path = document.createElementNS(svg.namespaceURI, "polyline");
        path.setAttribute(
          "points",
          line.map(([x, y]) => 2 + (120 * x) / Math.max(1, end) + "," + (28 - (26 * y) / peak)).join(" ") +
            (line.length === 1
              ? " " + (4 + (120 * line[0][0]) / Math.max(1, end)) + "," + (28 - (26 * line[0][1]) / peak)
              : ""),
        );
        path.setAttribute("class", pair && !i ? "bt-tags-base" : "");
        svg.append(path);
      });
      cell.append(svg);
    };
    const size = 12;
    for (const [i, v] of values.entries()) {
      if (i < page * size || i >= (page + 1) * size) continue;
      const row = el(tbody, "tr"),
        sample = sides.at(-1).get(v);
      el(row, "th", display(v)).scope = "row";
      if (compare) el(row, "td", format(reference(v), metric));
      el(row, "td", format(current(v), metric));
      if (compare)
        el(
          row,
          "td",
          deltas[i].text + (deltas[i].regression ? " ↑" : ""),
          deltas[i].regression ? "bt-tags-regression" : "",
        );
      const bars = el(row, "td", undefined, "bt-tags-bars");
      if (compare) bar(bars, reference(v), true);
      bar(bars, current(v), false);
      trends(el(row, "td"), v);
      el(row, "td", format(sample?.count, "count"));
      el(row, "td", format(sample?.errors, "count"));
    }
    if (values.length > size) {
      action(nav, "Previous", () => {
        page--;
        render();
      }).disabled = page === 0;
      el(nav, "span", page + 1 + " / " + Math.ceil(values.length / size));
      action(nav, "Next", () => {
        page++;
        render();
      }).disabled = (page + 1) * size >= values.length;
    }
  }
  render();
}
export { combineTags, tagChange, tagMetric, mountTagExplorer };
