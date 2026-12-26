export function comparisonWarnings(a, b) {
  // Both Studio and offline reports use these recorded settings, never the current project.
  const rows = [];
  const display = (v) => v == null || v === "" ? "Unknown" : v === true ? "Enabled" : v === false ? "Disabled" : String(v);
  function compare(label, left, right) {
    if (display(left) !== display(right)) rows.push([label, display(left), display(right)]);
  }
  const snapshots = (label, x, y) => {
    if (x && y) return true;
    rows.push([label, x ? "Recorded" : "Unavailable", y ? "Recorded" : "Unavailable"]);
    return false;
  };
  compare("Test", a.test, b.test);
  compare("Timing precision", a.metricsPrecision, b.metricsPrecision);
  const x = a.metadata, y = b.metadata;
  if (snapshots("Execution settings", x, y)) {
    for (const [field, label] of [
      ["version", "BreakTest version"], ["generators", "Generators"], ["os", "Controller OS"],
      ["arch", "Architecture"], ["cpus", "Controller CPUs"], ["httpVersion", "Default HTTP version"],
      ["keepAlive", "HTTP keep-alive"], ["verifyTls", "TLS verification"],
      ["connectionsPerHost", "Connections per host"],
    ]) compare(label, x[field], y[field]);
  }
  const s = a.scenario, t = b.scenario;
  if (!snapshots("Workload settings", s, t)) return rows;
  // Legacy snapshots summarize peaks. Comparing their labels against full
  // schedules would report a workload change even for identical tests.
  const sameFormat = (s.loadFormat ?? 0) === (t.loadFormat ?? 0);
  if (!sameFormat) {
    const format = scenario => scenario.loadFormat == null ? "Legacy summary" : "Schedule v" + scenario.loadFormat;
    rows.push(["Load cannot be compared exactly", format(s), format(t)]);
  }
  compare("Profile", s.profile ?? "Default", t.profile ?? "Default");
  compare("Duration limit (s)", s.durationSeconds, t.durationSeconds);
  compare("Maximum users", s.maxUsers ?? "Unlimited", t.maxUsers ?? "Unlimited");
  compare("Execution order", s.sequence ? "Sequential" : "Concurrent", t.sequence ? "Sequential" : "Concurrent");
  for (const key of ["setup", "teardown"]) {
    const names = (v) => Array.isArray(v) ? v.join(" → ") || "None" : null;
    compare(key === "setup" ? "Setup" : "Teardown", names(s[key]), names(t[key]));
  }
  const workloads = (v) => (Array.isArray(v.workloads) ? v.workloads : []).filter(w => typeof w?.name === "string");
  const left = workloads(s), right = workloads(t);
  const flow = w => sameFormat ? w.flow : w.flow?.split("\nprofile ")[0];
  const pairs = [];
  if (sameFormat) {
    const byName = list => new Map(list.map(w => [w.name, w]));
    const l = byName(left), r = byName(right);
    if (s.sequence && t.sequence) compare("Flow order", [...l.keys()].join(" → "), [...r.keys()].join(" → "));
    for (const name of new Set([...l.keys(), ...r.keys()])) pairs.push([l.get(name), r.get(name)]);
  } else {
    // Older distributed runs used the flow ID as the name. Reserve exact
    // names first, then consume each remaining flow occurrence at most once.
    const remaining = new Set(right);
    for (const key of [w => w.name, flow]) {
      const byKey = new Map();
      for (const w of remaining) {
        const id = key(w);
        if (!id) continue;
        if (!byKey.has(id)) byKey.set(id, []);
        byKey.get(id).push(w);
      }
      left.forEach((w, index) => {
        if (pairs[index]?.[1]) return;
        const match = byKey.get(key(w))?.shift();
        remaining.delete(match);
        pairs[index] = [w, match];
      });
    }
    for (const w of remaining) pairs.push([undefined, w]);
  }
  const lifecycle = w => w.open ? "Open arrivals" : w.newUserEachIteration ? "Fresh user" : "Returning user";
  for (const [l, r] of pairs) {
    const name = (l ?? r).name;
    if (!l || !r) {
      compare(name, l ? "Present" : "Absent", r ? "Present" : "Absent");
      continue;
    }
    compare(name + " · Flow", flow(l), flow(r));
    if (l.profile != null && r.profile != null) compare(name + " · Profile", l.profile, r.profile);
    // Legacy distributed snapshots omitted pacing and defaulted lifecycle differently.
    if (sameFormat) {
      compare(name + " · Load", l.load, r.load);
      compare(name + " · User lifecycle", lifecycle(l), lifecycle(r));
    }
    for (const [field, value] of [
      ["Browser", w => w.browser], ["Max users", w => w.maxUsers ?? "Unlimited"],
      ["Pacing", w => sameFormat ? w.pacing ?? "None" : null],
    ]) compare(name + " · " + field, value(l), value(r));
  }
  return rows;
}
