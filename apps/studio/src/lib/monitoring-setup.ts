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
export type Config = {
  configurations: Record<string, Target[]>;
  tests: Record<string, string[]>;
  selectedMachines?: Record<string, Record<string, string[]>>;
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
