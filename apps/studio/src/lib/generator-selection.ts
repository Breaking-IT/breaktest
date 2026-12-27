type Target = { weight: number; location: string; sourceIps?: string[] };
export type RunOptions = {
  targets: Record<string, Target>;
  inactive: Record<string, Target>;
  assign: Record<string, string[]>;
  csv: Record<string, { split: boolean; shuffle: boolean }>;
};

type Interfaces = Record<string, string[]>;

export function availableSources(ips: string[], interfaces?: Interfaces) {
  // A disconnected generator has no current inventory. Keep its saved choices.
  if (!interfaces || !ips.length) return ips;
  const available = new Set(Object.values(interfaces).flat());
  return ips.filter(ip => available.has(ip));
}

export function pruneSources(options: RunOptions, peers: Record<string, { interfaces?: Interfaces }>) {
  let changed = false;
  for (const group of [options.targets, options.inactive]) {
    for (const [id, target] of Object.entries(group)) {
      if (!target.sourceIps?.length) continue;
      const kept = availableSources(target.sourceIps, peers[id]?.interfaces);
      if (kept.length === target.sourceIps.length) continue;
      if (kept.length) target.sourceIps = kept;
      else delete target.sourceIps;
      changed = true;
    }
  }
  return changed;
}

export function parseWeight(input: string): number | undefined {
  const text = input.trim().replace(",", ".");
  if (!/^(?:\d+(?:\.\d*)?|\.\d+)$/.test(text)) return;
  const weight = Number(text);
  return Number.isFinite(weight) && weight > 0 ? weight : undefined;
}

export function readOptions(json: string | null): RunOptions {
  const empty = { targets: {}, inactive: {}, assign: {}, csv: {} };
  try {
    const saved = JSON.parse(json ?? "null");
    if (!saved?.targets) return empty;
    const { enabled, ...options } = saved;
    // The old distribution switch could leave targets on a standalone test.
    if (enabled === false)
      return { ...empty, ...options, inactive: saved.targets, targets: {} };
    return { ...empty, ...options };
  } catch {
    return empty;
  }
}

export function selectTarget(
  options: RunOptions,
  id: string,
  checked: boolean,
  location = "",
) {
  const { targets, inactive } = options;
  if (checked) {
    targets[id] = Object.hasOwn(inactive, id)
      ? inactive[id]
      : { weight: 1, location };
    delete inactive[id];
  } else if (Object.hasOwn(targets, id)) {
    inactive[id] = targets[id];
    delete targets[id];
    // An empty manual assignment must be reviewed, never silently expanded.
    for (const [key, list] of Object.entries(options.assign))
      options.assign[key] = list.filter((peer) => peer !== id);
  }
}

export function ensureRunTarget(options: RunOptions) {
  if (!Object.keys(options.targets).length) selectTarget(options, "local", true);
}

/** Whether a run needs the generator controller. Without explicit source IPs, this computer alone runs the test the
 * ordinary way, which also applies Studio's proxy, error policy and response body options. */
export function needsController(options: RunOptions): boolean {
  return !!options.targets.local?.sourceIps?.length || Object.keys(options.targets).some(id => id !== "local");
}

export function toggleRunTargets(
  options: RunOptions,
  ids: string[],
  checked: boolean,
  peers: Record<string, { location?: string }>,
) {
  // Keep local assignments intact when clearing the entire selection.
  const keepLocal = !checked && Object.keys(options.targets).every(id => ids.includes(id));
  for (const id of ids) {
    if (keepLocal && id === "local") continue;
    if (checked === Object.hasOwn(options.targets, id)) continue;
    selectTarget(options, id, checked, peers[id]?.location);
  }
  ensureRunTarget(options);
}

export function projectError(message: string) {
  const missing = message.match(
    /^.*?([^/\\]+):\d+:\d+: error: cannot resolve local import "([^"]+)" \[ts-import\]$/,
  );
  return missing
    ? `Cannot find ${missing[2]}. Restore the file or fix the import in ${missing[1]}, then save and retry.`
    : message;
}

// A test can override the location advertised by a generator. Keep members
// in the display order without changing the order used to assign setup flows.
export function locationGroups(
  ids: string[],
  options: RunOptions,
  reported: (id: string) => string | undefined,
) {
  const groups = new Map<string, string[]>();
  for (const id of ids) {
    const target = options.targets[id] ?? options.inactive[id];
    const location = target?.location?.trim() || reported(id)?.trim() || "";
    const members = groups.get(location) ?? [];
    members.push(id);
    groups.set(location, members);
  }
  return [...groups].sort(([a], [b]) =>
    a && b ? a.localeCompare(b) : Number(!a) - Number(!b),
  );
}

// Normalize within the relevant pool. A manually assigned flow or a
// browser flow may have fewer eligible generators than the test.
export function loadShares(ids: string[], targets: RunOptions["targets"]) {
  const shares = new Map<string, string>();
  let total = 0;
  for (const id of ids) {
    const weight = targets[id]?.weight;
    if (!(weight > 0)) return shares;
    total += weight;
  }
  if (!Number.isFinite(total)) return shares;
  for (const id of ids) {
    const percent = (targets[id].weight / total) * 100;
    shares.set(id, percent < 0.01 ? "<0.01%" : `${+percent.toFixed(2)}%`);
  }
  return shares;
}

type Peer = { ip?: string; busy?: boolean };

export function groupSelection(
  members: string[],
  targets: RunOptions["targets"],
  peers: Record<string, Peer>,
) {
  const count = members.filter((id) => Object.hasOwn(targets, id)).length;
  const available = members.filter((id) => peers[id] && !peers[id].busy);
  const all = count > 0 && available.every((id) => Object.hasOwn(targets, id));
  return { count, available, all, partial: count > 0 && !all };
}

export function generatorIPs(ids: string[], peers: Record<string, Peer>) {
  const addresses = new Set<string>();
  for (const id of ids) {
    const ip = peers[id]?.ip;
    if (id !== "local" && ip) addresses.add(ip);
  }
  return [...addresses].join("\n");
}

export function endpointProblem(address: string, proxy: string, listener = "") {
  try {
    const url = new URL(address);
    if (!["ws:", "wss:"].includes(url.protocol) || !url.hostname || url.username || url.password || url.hash)
      return "Use ws:// or wss:// without credentials or a fragment.";
    if (listener && !proxy.trim()) {
      const bound = new URL("ws://" + listener);
      const local = (host: string) => ["localhost", "127.0.0.1", "[::1]"].includes(host);
      const sameHost = bound.hostname === url.hostname ||
        (local(url.hostname) && (local(bound.hostname) || ["0.0.0.0", "[::]"].includes(bound.hostname)));
      if (sameHost && (url.port || (url.protocol === "wss:" ? "443" : "80")) === (bound.port || "80"))
        return "This is the controller. Enter the listening address shown in the load generator console.";
    }
  } catch {
    return "Enter a WebSocket URL starting with ws:// or wss://.";
  }
  if (proxy.trim()) {
    try {
      if (new URL(proxy).protocol === "http:") return "";
    } catch {
      // Show the same guidance for malformed and unsupported proxies.
    }
    return "Enter an HTTP proxy URL starting with http://.";
  }
  return "";
}

// Keep existing saved URLs without ports on their original WebSocket defaults.
export function generatorAddress(input: string, tls: boolean, existing = false) {
  const value = input.trim();
  const scheme = /^(wss?):\/\//i.exec(value);
  if (scheme) tls = scheme[1].toLowerCase() === "wss";
  const host = value.slice(scheme?.[0].length ?? 0);
  const match = /^(\[[^\]]+\]|[^\s:/@?#\\]+)(:\d+)?([/?].*)?$/.exec(host);
  if (!match || (!scheme && host.includes("://"))) return { host, tls, url: "" };
  const port = match[2] ?? (existing ? tls ? ":443" : ":80" : ":7357");
  const suffix = match[3] ?? "";
  const full = match[1] + port + suffix;
  return { host: existing ? full : host, tls, url: (tls ? "wss://" : "ws://") + full };
}

export function assignmentMembers(key: string, eligible: string[], assign: RunOptions["assign"]) {
  return assign[key] ?? (key.startsWith("flows:") ? eligible : eligible.slice(0, 1));
}

// Expand only small IPv4 networks. Treat every address as a potential
// endpoint, including both ends of a /31 and the single host of a /32.
export function generatorAddresses(input: string, tls: boolean, proxy = "", listener = "") {
  const unique = new Map<string, string>();
  const entries = input.split(/[\r\n,;]+/).map(s => s.trim()).filter(Boolean);
  for (const [index, entry] of entries.entries()) {
    const invalid = (reason: string) => ({ urls: [], problem: `Entry ${index + 1} · ${reason}` });
    let hosts = [entry];
    const bare = entry.replace(/^wss?:\/\//i, "");
    if ((bare === entry && /^\d+(?:\.\d+){3}\//.test(bare)) || /^[^/]+\/\d+(?::\d+)?$/.test(bare)) {
      const cidr = /^(\d+\.\d+\.\d+\.\d+)\/(29|30|31|32)(:\d+)?$/.exec(bare);
      if (!cidr) return invalid("Use an IPv4 range with /29, /30, /31 or /32.");
      const parts = cidr[1].split(".");
      if (parts.some(p => Number(p) > 255 || String(Number(p)) !== p))
        return invalid("Invalid IPv4 address.");
      const size = 2 ** (32 - Number(cidr[2]));
      const first = Math.floor(Number(parts.pop()) / size) * size;
      const prefix = entry.slice(0, entry.length - bare.length) + parts.join(".") + ".";
      hosts = Array.from({length: size}, (_, i) => prefix + (first + i) + (cidr[3] ?? ""));
    }
    for (const host of hosts) {
      const {url} = generatorAddress(host, tls);
      const problem = endpointProblem(url, proxy, listener);
      if (problem) return invalid(url ? problem : "Enter an IP or hostname with an optional port.");
      unique.set(new URL(url).href, url);
    }
  }
  return { urls: [...unique.values()], problem: unique.size ? "" : "Enter at least one address." };
}

// The interface name comes from a remote peer. Only put literal, validated
// tokens into a command that the user may run with administrator privileges.
export function aliasRange(device: string, start: string, count: number | undefined) {
  if (!/^[a-zA-Z0-9][a-zA-Z0-9_.-]*$/.test(device) ||
      !count || !Number.isInteger(count) || count < 1 || count > 1024) return;
  const octets = start.split(".");
  if (octets.length !== 4 || octets.some(o => !/^(0|[1-9]\d{0,2})$/.test(o) || +o > 255)) return;
  const first = octets.reduce((n, o) => n * 256 + Number(o), 0);
  if (first < 2 ** 24 || first + count > 224 * 2 ** 24) return;
  const ips = Array.from({length: count}, (_, i) =>
    [24, 16, 8, 0].map(shift => ((first + i) >>> shift) & 255).join("."));
  return {
    ips,
    command: `sudo bt network-helper --interface ${device} --start ${start} --count ${count} --apply`,
  };
}
