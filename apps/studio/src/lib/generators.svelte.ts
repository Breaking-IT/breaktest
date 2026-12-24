import { timestampLog } from "./run-log";
import { awsLocation, timeLimitWarning } from "./cloud-startup.ts";
import { CloudSession } from "./cloud.svelte";
import { LiveScatter, mergeScatterSamples, scatterLimit } from "./live-chart.ts";
import { rawSamples, type RawSamples } from "./raw-samples.ts";
import type { RawRows, RawPoint, ScatterSeries, Tick, RunError } from "./backend";
import { GeneratorTimeline } from "./generator-timeline";
import { generatorTicks, monotonic, RunFeed, type AttachedRun } from "./run-attach.ts";
import {
  ensureRunTarget,
  needsController,
  toggleRunTargets,
  projectError,
  readOptions,
  selectTarget,
} from "./generator-selection.ts";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

export type Generator = {
  id: string;
  ip?: string;
  location: string;
  version: string;
  os: string;
  browser: boolean;
  cpu: number;
  memory: number;
  connection?: string;
  listenAddress?: string;
  busy?: boolean;
  reconnects?: number;
  wsRxBps?: number;
  wsTxBps?: number;
  delivery?: {
    queuedBytes: number;
    peakQueuedBytes?: number;
    limitBytes: number;
    outstanding: number;
    retries: number;
    ackMs: number | null;
  };
  requests?: number;
  errors?: number;
  users?: number;
  lost?: boolean;
  settled?: boolean;
  weight?: number;
};
export type Endpoint = {
  label: string;
  url: string;
  proxy: string;
  token: string;
  insecure: boolean;
  shared: boolean;
};
type Settings = {
  outgoing: Endpoint[];
  shared: string;
  incoming: {
    url: string;
    token: string;
    cert: string;
    key: string;
    enabled: boolean;
  };
};
export type ActiveListener = Settings["incoming"] & {
  address: string;
  hostname?: string;
};
type Entry = { key: string; name: string; flow: string; browser: boolean };
type Event = { type: "rawPoints"; run: string; rows: RawRows } | ControllerEvent;
type ControllerEvent = {
  type: "monitorLog" | "token" | "generators" | "connectionError" | "configured" | "preview" |
    "plan" | "startup" | "ready" | "scatter" | "running" | "progress" | "stage" |
    "state" | "reconnecting" | "recovered" | "degraded" | "finished" | "error" | "exit";
  items: Record<string, Generator>;
  listeners?: Record<string, string>;
  listenAddress?: string;
  revision?: number;
  hostname?: string;
  item: Generator;
  stage: string;
  step: string;
  tick?: Tick;
  run: string;
  series: ScatterSeries;
  points?: RawPoint[];
  action: string;
  message: string;
  value: string;
  label: string;
  rows: { id: string; label: string; load: string }[];
  flows: Entry[];
  files: string[];
  durationSeconds?: number;
  path: string;
  test: string;
  generator: string;
  workers: string[];
  summary?: {
    id: string;
    name: string;
    status: string;
    totals?: { requests: { count: number; errors: number } };
  };
};
const command = (message: object) => invoke("generator_command", { message });
export class GeneratorSession {
  constructor(private readonly currentBuffers: () => Record<string, string>) {}

  settings = $state<Settings>({
    outgoing: [],
    shared: "",
    incoming: {
      url: "127.0.0.1:7357",
      token: "",
      cert: "",
      key: "",
      enabled: false,
    },
  });
  readonly cloud = new CloudSession(this);
  refreshing = $state(false);
  async refreshConnections() {
    if (this.busy || this.refreshing) return;
    this.refreshing = true;
    try {
      for (const entry of this.settings.outgoing) {
        if (!Object.values(this.peers).some(p => p.connection === entry.label))
          await this.connect(entry);
      }
      for (const instance of Object.keys(this.cloud.machines))
        void this.cloud.connect(instance);
      await this.send({ type: "status" });
    } finally {
      this.refreshing = false;
    }
  }
  peers = $state<Record<string, Generator>>({});
  listenAddress = $state("");
  private listenerRevision = 0;
  private pendingListener?: Settings["incoming"];
  activeListener = $state<ActiveListener>();
  preview = $state<ControllerEvent["rows"]>([]);
  live = $state<Record<string, Generator>>({});
  options = $state(readOptions(null));
  known = $state<Record<string, Generator>>({});
  /** The next run goes through the controller. */
  get enabled() {
    return needsController(this.options);
  }
  // The controller learns the generator ID only after authentication.
  // Remember which test requested each endpoint until its first hello.
  private pendingAdds = $state<Record<string, string>>({});
  get pendingConnections() {
    return this.settings.outgoing.filter(e => this.pendingAdds[e.label] === this.key);
  }
  connectionErrors = $state<Record<string, string>>({});
  flows = $state<Entry[]>([]);
  files = $state<string[]>([]);
  private testSeconds = $state(0);
  /** Selected AWS machines that shut down before the test would end. */
  timeLimit(now: number) {
    const launched = Object.keys(this.options.targets)
      .map((id) => this.cloud.machines[this.peers[id]?.connection ?? ""]?.launchedAt)
      .filter((at) => at !== undefined);
    return timeLimitWarning(launched, this.testSeconds, now);
  }
  stage = $state("");
  startup = $state("scripts");
  readyWorkers = $state<string[]>([]);
  totalWorkers = $state(0);
  ticks = $state.raw<Tick[]>([]);
  recentErrors = $state.raw<RunError[]>([]);
  startMs = $state(0);
  clockStart = $state<number>();
  pausedAt = $state<number>();
  private timeline = new GeneratorTimeline();
  runId = $state<string>();
  logs = $state<string[]>([]);
  private scatterKey: string | null = null;
  private scatterTail: RawPoint[] = [];
  private liveScatter = new LiveScatter();
  private pendingPoints: RawPoint[] = [];
  private scatterFrame = 0;
  private collectScatter(rows: RawRows) {
    const key = this.scatterKey;
    if (!key) return;
    for (const row of rows) {
      if (row.points?.length && JSON.stringify([row.kind, row.name, row.parent ?? null]) === key) {
        // Bound the background-tab buffer by samples, not generator count.
        for (const point of row.points) this.pendingPoints.push(point);
        if (this.pendingPoints.length > scatterLimit * 2)
          this.pendingPoints = this.pendingPoints.slice(-scatterLimit);
      }
    }
    if (!this.pendingPoints.length || this.scatterFrame) return;
    this.scatterFrame = requestAnimationFrame(() => {
      this.scatterFrame = 0;
      const points = this.pendingPoints;
      this.pendingPoints = [];
      this.rawPoints = new Map([[key, rawSamples(this.liveScatter.append(points))]]);
    });
  }
  rawPoints = $state.raw(new Map<string, RawSamples>());
  scatterMessage = $state("");
  selectScatter = (key: string | null) => {
    this.scatterKey = key;
    cancelAnimationFrame(this.scatterFrame);
    this.scatterFrame = 0;
    this.pendingPoints = [];
    this.liveScatter = new LiveScatter();
    this.scatterTail = [];
    this.rawPoints = new Map();
    this.scatterMessage = "";
    if (!this.runId) return;
    void command({
      type: "scatter",
      run: this.runId,
      series: key ? JSON.parse(key) : null,
    }).catch((error) => {
      if (key === this.scatterKey) this.scatterMessage = String(error);
    });
  };
  private frame = 0;
  private addSample(item: Generator, tick: Tick) {
    this.timeline.add(item.id, item.cpu, tick);
    if (tick.recentErrors?.length)
      this.recentErrors = [...tick.recentErrors, ...this.recentErrors]
        .sort((a, b) => b.endMs - a.endMs)
        .slice(0, 20);
    if (!this.frame)
      this.frame = requestAnimationFrame(() => {
        this.frame = 0;
        this.ticks = this.timeline.snapshot();
      });
  }
  busy = $state(false);
  paused = $state(false);
  stopping = $state(false);
  finalizing = $state(false);
  result = $state<ControllerEvent["summary"]>();
  notice = $state("");
  error = $state("");
  loaded = $state(false);
  inspected = $state(false);
  private path = "";
  private test = "";
  get problem() {
    if (!this.enabled) return "";
    const { targets, assign } = this.options;
    const ids = Object.keys(targets);
    for (const id of ids) {
      if (!this.peers[id]) return `${id} is offline. Reconnect or deselect it.`;
      if (this.peers[id].busy) return `${id} is busy. Wait or deselect it.`;
      if (!(targets[id].weight > 0))
        return `Set a positive weight for ${id}.`;
    }
    const selected = new Set(ids);
    for (const flow of this.flows) {
      const compatible = (id: string) =>
        selected.has(id) && (!flow.browser || this.peers[id]?.browser);
      const explicit = assign[flow.key];
      if (explicit && (!explicit.length || !explicit.every(compatible)))
        return `Check the assignment for ${flow.name} in Configure.`;
      if (!ids.some(compatible))
        return `Select a browser generator for ${flow.name}.`;
    }
    return "";
  }
  get ready() {
    return this.enabled && this.inspected && !this.problem;
  }
  toggle(ids: string[], checked: boolean) {
    const first = !this.enabled;
    toggleRunTargets(this.options, ids, checked, this.peers);
    this.save();
    if (!this.enabled) this.error = "";
    else if (first) void this.inspect();
  }
  private get key() {
    return "bt-distribution:" + JSON.stringify([this.path, this.test]);
  }
  private foundRun!: (run: AttachedRun<Event> | null) => void;
  /** The distributed run this interface found under way when it started, once it has looked. */
  readonly restored = new Promise<AttachedRun<Event> | null>((resolve) => { this.foundRun = resolve; });
  /** Shows what the desktop shell kept of a run, up to where its events go on. */
  private restore(run: AttachedRun<Event>, apply: (event: { payload: Event }, at: number) => void) {
    this.path = run.path;
    this.test = run.test;
    this.options = readOptions(localStorage.getItem(this.key));
    this.stage = "Starting";
    this.busy = true;
    for (const { at, event } of run.entries) {
      if (!event) continue;
      apply({ payload: event }, at);
      if (event.type === "running")
        for (const item of Object.values(run.items))
          apply({ payload: { type: "progress", item } as ControllerEvent }, at);
    }
    for (const { id, tick } of generatorTicks(run))
      this.timeline.add(id, run.items[id]?.cpu ?? 0, tick);
    this.ticks = this.timeline.snapshot();
    this.recentErrors = run.errors;
  }
  async open(onFinish: () => void) {
    const feed = new RunFeed();
    let connectAfter = false;
    const apply = (
      { payload: e }: { payload: Event }, at = Date.now()) => {
        switch (e.type) {
          case "token":
            this.settings.incoming.token = e.value;
            break;
          case "generators":
            for (const g of Object.values(e.items)) {
              const m = g.connection && this.cloud.machines[g.connection];
              if (m) {
                g.ip = m.ip ?? g.ip;
                g.location = awsLocation(m.region);
              }
            }
            this.peers = e.items;
            this.listenAddress = e.listeners?.incoming ?? "";
            if (this.activeListener?.address !== this.listenAddress)
              this.activeListener = undefined;
            this.preview = [];
            for (const g of Object.values(e.items))
              if (g.connection) {
                delete this.connectionErrors[g.connection];
                this.known[g.id] = g;
              }
            this.selectConnected();
            break;
          case "connectionError":
            this.connectionErrors[e.label] = e.message;
            break;
          case "configured":
            if (
              e.label === "incoming" &&
              e.revision === this.listenerRevision
            ) {
              this.activeListener =
                e.listenAddress && this.pendingListener
                  ? {
                      ...this.pendingListener,
                      address: e.listenAddress,
                      hostname: e.hostname,
                    }
                  : undefined;
              this.pendingListener = undefined;
            }
            delete this.connectionErrors[e.label];
            break;
          case "preview":
            if (e.path === this.path && e.test === this.test)
              this.preview = e.rows;
            break;
          case "plan":
            if (e.path !== this.path || e.test !== this.test) break;
            this.flows = e.flows;
            this.files = e.files;
            this.testSeconds = e.durationSeconds ?? 0;
            this.inspected = true;
            for (const f of e.files)
              this.options.csv[f] ??= { split: true, shuffle: false };
            break;
          case "startup":
            this.startup = e.step;
            break;
          case "ready":
            if (!this.readyWorkers.includes(e.generator))
              this.readyWorkers.push(e.generator);
            break;
          case "rawPoints":
            if (e.run === this.runId) this.collectScatter(e.rows);
            break;
          case "scatter": {
            const key = JSON.stringify(e.series);
            if (e.run !== this.runId || key !== this.scatterKey) break;
            this.scatterMessage = e.message ?? "";
            if (e.points) {
              this.scatterTail = mergeScatterSamples(this.scatterTail, e.points);
              this.rawPoints = new Map([[key, rawSamples(this.liveScatter.snapshot(this.scatterTail))]]);
            }
            break;
          }
          case "monitorLog":
            if (e.run === this.runId) {
              this.logs.push(timestampLog(e.message, new Date(at)));
              if (this.logs.length > 2000) this.logs.shift();
            }
            break;
          case "running":
            this.logs = [];
            this.runId = e.run;
            this.totalWorkers = e.workers.length;
            this.busy = true;
            this.stage = "Preparing workers";
            this.result = undefined;
            this.live = Object.fromEntries(
              e.workers.map((id) => [id, { ...this.peers[id] }]),
            );
            break;
          case "progress":
            this.live[e.item.id] = e.item;
            if (e.tick) this.addSample(e.item, e.tick);
            break;
          case "stage": {
            if (this.clockStart === undefined) {
              this.startup = "metrics";
              this.clockStart = monotonic(at);
              this.startMs = at;
            }
            const [group, index] = e.stage.split(":");
            const flow = this.flows.find((item) => item.key === e.stage);
            const label =
              group === "setup"
                ? "Setup"
                : group === "teardown"
                  ? "Teardown"
                  : "Running";
            this.stage = index && flow ? label + " · " + flow.name : label;
            break;
          }
          case "state":
            this.busy = e.action !== "idle";
            this.paused = e.action === "pause";
            this.finalizing = e.action === "finalize";
            this.stopping = this.finalizing || e.action === "stop";
            this.pausedAt = this.paused ? this.pausedAt ?? monotonic(at) : undefined;
            break;
          case "reconnecting":
            this.notice = "Reconnecting to " + e.generator + " (30 seconds)";
            break;
          case "recovered":
            this.notice = e.generator + " reconnected";
            break;
          case "degraded":
            this.notice = "Degraded run · lost " + e.generator;
            if (this.live[e.generator]) this.live[e.generator].lost = true;
            break;
          case "finished":
            this.runId = undefined;
            this.result = e.summary;
            this.busy = this.paused = this.stopping = this.finalizing = false;
            onFinish();
            if (connectAfter) void this.configure(false);
            connectAfter = false;
            break;
          case "error":
            if (
              e.path &&
              (e.path !== this.path || e.test !== this.test || !this.enabled)
            )
              break;
            this.error = projectError(e.message);
            if (this.stage === "Starting") this.busy = false;
            break;
          case "exit":
            this.activeListener = this.pendingListener = undefined;
            this.listenAddress = "";
            this.peers = {};
            this.error =
              "The load generator controller exited. Open Configure and reconnect.";
            this.busy = false;
            break;
        }
    };
    const unlisten = await listen<Event & { seq?: number }>("generator-event",
      (event) => feed.receive(() => apply(event), event.payload.seq));
    const run = await invoke<AttachedRun<Event> | null>("run_attach", { distributed: true }).catch(() => null);
    if (run) this.restore(run, apply);
    feed.release(run?.seq);
    this.foundRun(run);
    try {
      const saved = await invoke<Settings | null>("generator_settings");
      if (saved) this.settings = saved;
      this.loaded = true;
      if (run) {
        // The controller keeps its connections, and changes none of them during a run.
        connectAfter = true;
        await this.send({ type: "status" });
      } else if (saved && (saved.incoming.enabled || saved.outgoing.length))
        await this.configure(false);
    } catch (e) {
      this.loaded = true;
      this.error = String(e);
    }
    return unlisten;
  }
  async send(message: object) {
    try {
      await command(message);
    } catch (e) {
      this.error = String(e);
      this.busy = false;
    }
  }
  select(path: string, test: string) {
    if (this.path === path && this.test === test) {
      if (!this.busy && this.enabled) void this.inspect();
      return;
    }
    if (!this.busy) {
      this.result = undefined;
      this.notice = "";
    }
    this.path = path;
    this.test = test;
    this.preview = [];
    this.flows = [];
    this.files = [];
    this.testSeconds = 0;
    this.inspected = false;
    this.error = "";
    this.options = readOptions(localStorage.getItem(this.key));
    ensureRunTarget(this.options);
    if (!this.busy) {
      if (this.enabled) void this.inspect();
      else if (!this.peers.local) void this.send({ type: "status" });
    }
  }
  save() {
    this.preview = [];
    localStorage.setItem(this.key, JSON.stringify(this.options));
  }
  async inspect() {
    if (!this.test) return;
    this.inspected = false;
    this.preview = [];
    this.error = "";
    await this.send({ type: "status" });
    await this.send({ type: "inspect", path: this.path, test: this.test, buffers: this.currentBuffers() });
  }
  async saveSettings() {
    try {
      await invoke("generator_settings", {
        settings: $state.snapshot(this.settings),
      });
    } catch (e) {
      this.error = String(e);
    }
  }
  private connect(entry: Endpoint) {
    return this.send({
      ...entry,
      type: "connect",
      token: entry.shared ? this.settings.shared : entry.token,
    });
  }
  private selectConnected() {
    const ids: string[] = [];
    for (const {id, location, connection} of Object.values(this.peers)) {
      if (!connection || !Object.hasOwn(this.pendingAdds, connection)) continue;
      const key = this.pendingAdds[connection];
      delete this.pendingAdds[connection];
      if (key === this.key) ids.push(id);
      else {
        const options = readOptions(localStorage.getItem(key));
        if (!Object.hasOwn(options.targets, id)) {
          selectTarget(options, id, true, location);
          localStorage.setItem(key, JSON.stringify(options));
        }
      }
    }
    if (ids.length) this.toggle(ids, true);
  }
  async addEndpoints(entries: Endpoint[]) {
    const key = this.key;
    const saved = new Map(this.settings.outgoing.map(e => [new URL(e.url).href, e]));
    const additions: Endpoint[] = [];
    const requested = entries.map(entry => {
      const existing = saved.get(new URL(entry.url).href);
      if (existing) return existing;
      additions.push(entry);
      return entry;
    });
    this.error = "";
    const previous = this.settings.outgoing;
    this.settings.outgoing = [...previous, ...additions];
    await this.saveSettings();
    if (this.error) {
      this.settings.outgoing = previous;
      return false;
    }
    for (const entry of requested) this.pendingAdds[entry.label] = key;
    this.selectConnected();
    for (const entry of requested) {
      if (this.pendingAdds[entry.label]) await this.connect(entry);
    }
    return !this.error;
  }
  async saveEndpoint(entry: Endpoint) {
    this.error = "";
    const outgoing = this.settings.outgoing;
    const index = outgoing.findIndex((e) => e.label === entry.label);
    const previous = outgoing[index];
    outgoing[index] = entry;
    await this.saveSettings();
    if (this.error) {
      outgoing[index] = previous;
      return false;
    }
    await this.connect(entry);
    return !this.error;
  }
  async configure(save = true) {
    this.error = "";
    if (save) {
      await this.saveSettings();
      if (this.error) return;
    }
    const incoming = $state.snapshot(this.settings.incoming);
    this.activeListener = undefined;
    this.pendingListener = incoming;
    await this.send({
      ...incoming,
      revision: ++this.listenerRevision,
      type: incoming.enabled ? "listen" : "remove",
      label: "incoming",
    });
    for (const entry of this.settings.outgoing) await this.connect(entry);
    await this.send({ type: "status" });
  }
  async start(name: string, description: string, preview = false) {
    this.error = this.notice = "";
    if (!preview) {
      cancelAnimationFrame(this.frame);
      this.frame = 0;
      this.timeline = new GeneratorTimeline();
      this.ticks = [];
      this.recentErrors = [];
      this.clockStart = this.pausedAt = undefined;
      this.readyWorkers = [];
      this.totalWorkers = 0;
      this.live = {};
      this.result = undefined;
      this.stopping = this.paused = this.finalizing = false;
      this.startup = "scripts";
      this.stage = "Starting";
      this.busy = true;
    }
    const { targets, assign, csv } = this.options;
    this.save();
    await this.send({
      type: preview ? "preview" : "start",
      ...(preview ? { buffers: this.currentBuffers() } : {}),
      path: this.path,
      test: this.test,
      name,
      description,
      targets: Object.entries(targets).map(([id, t]) => ({
        id,
        weight: t.weight,
        location: t.location?.trim() || "",
      })),
      assign,
      csv,
    });
  }
}
