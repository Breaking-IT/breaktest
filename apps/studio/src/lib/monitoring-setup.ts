export type Target = {
  id: string;
  source: string;
  address: string;
  via: string;
  credential: string;
  intervalSeconds: number;
  preset: string;
  include: string[];
  exclude: string[];
  devices: Record<string, string[]>;
};
export const statisticLabels = {
  min: "Minimum",
  avg: "Average",
  p50: "p50",
  p75: "p75",
  p90: "p90",
  p95: "p95",
  p99: "p99",
  max: "Maximum",
} as const;
export type Statistic = keyof typeof statisticLabels;
/** A pass/fail limit on a server metric. Without a device it applies to each of them. */
export type Limit = {
  machine: string;
  metric: string;
  device?: string;
  statistic?: Statistic;
  lt?: number;
  lte?: number;
  gt?: number;
  gte?: number;
};
export type Config = {
  configurations: Record<string, Target[]>;
  tests: Record<string, string[]>;
  selectedMachines?: Record<string, Record<string, string[]>>;
  limits?: Record<string, Limit[]>;
};
export type Machine = { group: string; index: number; target: Target };
export type Discovery = Record<
  string,
  number | { count: number; devices: string[] }
>;
export function machine(): Target {
  return {
    id: "",
    source: "ssh",
    address: "",
    via: "",
    credential: "",
    intervalSeconds: 5,
    preset: "default",
    include: [],
    exclude: [],
    devices: {},
  };
}
export function settings(text: string): Config {
  const config: Config = JSON.parse(text || '{"configurations":{},"tests":{}}');
  for (const [key, items] of Object.entries(config.configurations))
    config.configurations[key] = items.map((t) => ({ ...machine(), ...t }));
  return config;
}
export function machines(c: Config): Machine[] {
  return Object.entries(c.configurations).flatMap(([group, items]) =>
    items.map((target, index) => ({ group, index, target })),
  );
}
export function enabled(c: Config, test: string, m: Machine) {
  return (
    c.tests[test]?.includes(m.group) &&
    (c.selectedMachines?.[test]?.[m.group]?.includes(m.target.id) ?? true)
  );
}
export function selectMachine(
  c: Config,
  test: string,
  m: Machine,
  on: boolean,
) {
  const { group, target } = m;
  const groups = new Set(c.tests[test] ?? []);
  const all = c.configurations[group].map((t) => t.id);
  const ids = new Set(
    groups.has(group) ? (c.selectedMachines?.[test]?.[group] ?? all) : [],
  );
  if (on) ids.add(target.id);
  else ids.delete(target.id);
  if (ids.size) groups.add(group);
  else groups.delete(group);
  c.tests[test] = [...groups];
  if (ids.size && ids.size < all.length) {
    c.selectedMachines ??= {};
    const selection = (c.selectedMachines[test] ??= {});
    selection[group] = [...ids];
  } else if (c.selectedMachines?.[test]) delete c.selectedMachines[test][group];
}
export function editMachine(
  c: Config,
  test: string,
  original: Machine | undefined,
  target?: Target,
) {
  if (!original) {
    if (!target) return;
    let group = target.id;
    for (let i = 2; group in c.configurations; i++) group = target.id + " " + i;
    c.configurations[group] = [target];
    selectMachine(c, test, { group, index: 0, target }, true);
    return;
  }
  const { group, index } = original;
  const items = c.configurations[group];
  const old = items[index].id;
  for (const [name, rules] of Object.entries(c.limits ?? {}))
    setLimits(
      c,
      name,
      rules.flatMap((l) =>
        l.machine !== old ? [l] : target ? [{ ...l, machine: target.id }] : [],
      ),
    );
  if (target) items[index] = target;
  else items.splice(index, 1);
  for (const name of Object.keys(c.tests)) {
    const selection = c.selectedMachines?.[name];
    const ids = selection?.[group];
    if (ids && selection)
      selection[group] = ids.flatMap((id) =>
        id !== old ? [id] : target ? [target.id] : [],
      );
    if (!items.length || selection?.[group]?.length === 0) {
      c.tests[name] = c.tests[name].filter((g) => g !== group);
      if (selection) delete selection[group];
    }
  }
  if (!items.length) delete c.configurations[group];
}
const defaults = [
  "node_cpu_seconds_total",
  "node_memory_MemTotal_bytes",
  "node_memory_MemAvailable_bytes",
  "node_network_receive_bytes_total",
  "node_network_transmit_bytes_total",
  "node_disk_read_bytes_total",
  "node_disk_written_bytes_total",
  "process_cpu_usage",
  "system_cpu_usage",
  "jvm_memory_used_bytes",
  "jvm_memory_max_bytes",
  "process_resident_memory_bytes",
  "process_cpu_seconds_total",
  "http_server_requests_seconds_count",
  "http_server_requests_seconds_sum",
  "jvm_gc_pause_seconds_sum",
  "jvm_gc_pause_seconds_count",
];
// Hosts run hundreds of processes, so this group records only the chosen names.
export const named = (m: string) => m === "linux_process";
export function picked(t: Target, m: string) {
  return (
    (!named(m) || !!t.devices[m]?.length) &&
    !t.exclude.includes(m) &&
    (t.include.includes(m) ||
      t.preset === "all" ||
      (t.preset !== "custom" &&
        (m.startsWith("linux_") || defaults.includes(m))))
  );
}
export function toggle(t: Target, m: string, on: boolean) {
  t.include = t.include.filter((x) => x !== m);
  t.exclude = t.exclude.filter((x) => x !== m);
  if (on) t.include.push(m);
  else t.exclude.push(m);
}
export function selectDevices(t: Target, m: string, ids: string[] | undefined) {
  if (ids?.length) t.devices[m] = ids;
  else delete t.devices[m];
  toggle(t, m, ids === undefined || ids.length > 0);
}

/** The metrics a limit can use. Names and units match `METRICS` in bt-results. */
export const limitMetrics: Record<
  string,
  { label: string; unit: string; sources: string[]; device?: string }
> = {
  cpu: { label: "CPU", unit: "%", sources: ["ssh", "prometheus"] },
  memory: { label: "Memory", unit: "%", sources: ["ssh"] },
  load: { label: "Load (1 minute)", unit: "", sources: ["ssh"] },
  diskSpace: { label: "Disk space used", unit: "%", sources: ["ssh"], device: "mount" },
  networkReceived: { label: "Network received", unit: "MiB/s", sources: ["ssh"], device: "interface" },
  networkSent: { label: "Network sent", unit: "MiB/s", sources: ["ssh"], device: "interface" },
  processCpu: { label: "Process CPU", unit: "%", sources: ["ssh"], device: "process" },
  processMemory: { label: "Process memory", unit: "MiB", sources: ["ssh"], device: "process" },
  appCpu: { label: "Application CPU", unit: "%", sources: ["prometheus"] },
  heap: { label: "JVM heap used", unit: "MiB", sources: ["prometheus"] },
};
export const limitConditions = { lte: "≤", lt: "<", gte: "≥", gt: ">" } as const;
export type LimitCondition = keyof typeof limitConditions;
export function limitCondition(l: Limit): LimitCondition {
  const keys = Object.keys(limitConditions) as LimitCondition[];
  return keys.find((k) => l[k] !== undefined) ?? "lte";
}
export function withCondition(l: Limit, key: LimitCondition, value: number): Limit {
  const { lt, lte, gt, gte, ...rest } = l;
  return { ...rest, [key]: value };
}
export function setLimits(c: Config, test: string, limits: Limit[]) {
  if (limits.length) (c.limits ??= {})[test] = limits;
  else if (c.limits) {
    delete c.limits[test];
    if (!Object.keys(c.limits).length) delete c.limits;
  }
}
