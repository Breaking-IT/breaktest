import { defaultRegion, regions, type Size } from "./cloud-pricing.ts";
import { invoke } from "@tauri-apps/api/core";
import type { LaunchBatch } from "./cloud-startup.ts";
import type { GeneratorSession } from "./generators.svelte";

import { profileKey, type Credentials, type SecurityGroup } from "./cloud-preferences.ts";

type Machine = {
  instance: string;
  region: string;
  size: string;
  launchedAt: number;
  ip?: string;
  status: string;
  error?: string;
  waiting: boolean;
  stopping: boolean;
};

const pause = () => new Promise((resolve) => setTimeout(resolve, 2500));

// Lives with the controller, so closing the dialog cannot strand a launch.
export class CloudSession {
  constructor(private controller: GeneratorSession) {}
  batch = $state<LaunchBatch>();
  machines = $state<Record<string, Machine>>({});
  error = $state("");
  pending = $state("");
  count = $state<number | undefined>(1);
  get validCount() {
    return (
      this.count !== undefined &&
      Number.isInteger(this.count) &&
      this.count > 0 &&
      this.count <= 0xffffffff
    );
  }
  get stopping() {
    return Object.values(this.machines).some((m) => m.stopping);
  }
  get connected() {
    return Object.values(this.controller.peers).filter(
      (p) => p.connection && this.machines[p.connection],
    ).length;
  }
  // Limit concurrent AWS CLI processes while a large group is booting.
  private active = 0;
  private queue: (() => void)[] = [];
  private async limited<T>(action: () => Promise<T>): Promise<T> {
    if (this.active >= 6)
      await new Promise<void>((resolve) => this.queue.push(resolve));
    else this.active++;
    try {
      return await action();
    } finally {
      const next = this.queue.shift();
      if (next) next();
      else this.active--;
    }
  }
  size = $state<Size>("c8g.medium");
  region = $state(regions.find(r => r.id === localStorage.getItem("bt-aws-region"))?.id ?? defaultRegion);
  profile = $state(localStorage.getItem(profileKey) ?? "default");

  private byInstance = $derived.by(() =>
    new Map(Object.values(this.controller.peers).map((p) => [p.connection, p])),
  );
  peer(instance: string) {
    return this.byInstance.get(instance);
  }
  async createGroup(credentials: Credentials) {
    if (this.pending) return;
    this.pending = "Creating security group…";
    this.error = "";
    try {
      return await invoke<SecurityGroup>("cloud_group", { credentials });
    } catch (e) {
      this.error = String(e);
    } finally {
      this.pending = "";
    }
  }
  async launch(credentials: Credentials, group: string, account: string, ami: string) {
    if (
      this.pending ||
      this.controller.busy ||
      this.stopping ||
      !group ||
      this.count === undefined || !this.validCount
    )
      return;
    const count = this.count;
    this.batch = { count, ids: null };
    this.pending =
      count === 1
        ? "Requesting an EC2 instance…"
        : `Requesting ${count} EC2 instances…`;
    this.error = "";
    const size = this.size;
    const launchedAt = Date.now();
    try {
      const outcome = await invoke<{instances:string[]} | {updatedAmi:string}>("cloud_launch", {
        count,
        account,
        ami,
        credentials,
        size,
        group,
      });
      if ("updatedAmi" in outcome) {
        this.batch = undefined;
        return outcome.updatedAmi;
      }
      const { instances } = outcome;
      this.batch = instances.length ? { count, ids: instances } : undefined;
      if (instances.length !== count)
        this.error = `AWS returned ${instances.length} of ${count} instance IDs. Check EC2 before retrying.`;
      for (const instance of instances) {
        this.machines[instance] = {
          instance,
          region: credentials.region,
          size,
          launchedAt,
          status: "Starting",
          waiting: false,
          stopping: false,
        };
        void this.connect(instance);
      }
    } catch (e) {
      this.batch = undefined;
      this.error = String(e);
    } finally {
      this.pending = "";
    }
  }
  async connect(instance: string) {
    const m = this.machines[instance];
    if (!m || m.waiting || m.stopping || this.peer(instance)) return;
    m.waiting = true;
    m.error = "";
    m.status = m.ip ? "Reconnecting…" : "Waiting for a public IP…";
    const deadline = Date.now() + 180_000;
    try {
      let forwarded = false;
      while (Date.now() < deadline && !m.stopping) {
        if (this.peer(instance)) return;
        if (!forwarded) {
          const result = await this.limited(async () => {
            if (m.stopping || this.machines[instance] !== m) return;
            return invoke<{ ip?: string; forwarded?: boolean }>(
              "cloud_connect",
              { instance },
            );
          });
          if (!result || m.stopping) return;
          m.ip = result.ip;
          forwarded = !!result.forwarded;
          if (m.ip)
            m.status = forwarded
              ? "Authenticating…"
              : "Waiting for the generator on TCP 7357…";
        } else if (!this.controller.busy) {
          // A new connection is announced anyway; asking during a run would reset its clock.
          await this.controller.send({ type: "status" });
        }
        await pause();
      }
      if (!m.stopping && !this.peer(instance))
        m.error =
          this.controller.connectionErrors[instance] ||
          "Connection timed out. Check the public IP and TCP 7357 rule, then refresh or terminate the instance.";
    } catch (e) {
      m.error = String(e);
    } finally {
      m.waiting = false;
      m.status = "Offline";
    }
  }
  async terminateAll() {
    const ids = Object.keys(this.machines);
    if (
      this.pending ||
      this.controller.busy ||
      this.stopping ||
      ids.some((id) => this.peer(id)?.busy)
    )
      return;
    this.error = "";
    await Promise.all(ids.map((id) => this.terminate(id)));
    const remaining = ids.filter((id) => this.machines[id]).length;
    if (remaining)
      this.error = `Could not terminate ${remaining} of ${ids.length}. Check the affected instances below and retry.`;
  }
  async terminate(instance: string) {
    const m = this.machines[instance];
    if (!m || this.controller.busy || m.stopping || this.peer(instance)?.busy)
      return;
    m.stopping = true;
    m.error = "";
    try {
      await this.limited(() => invoke("cloud_terminate", { instance }));
      await this.controller.send({ type: "remove", label: instance });
      for (const g of Object.values(this.controller.known)) {
        if (g.connection !== instance) continue;
        this.controller.toggle([g.id], false);
        delete this.controller.known[g.id];
      }
      delete this.machines[instance];
      if (this.batch?.ids && !this.batch.ids.some(id => this.machines[id]))
        this.batch = undefined;
      delete this.controller.connectionErrors[instance];
    } catch (e) {
      m.stopping = false;
      m.error = String(e);
    }
  }
}
