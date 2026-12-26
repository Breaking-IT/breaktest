import { formatDuration } from "./load-model.ts";

export const awsLocation = (region: string) => "AWS · " + region;

// cloud-init.sh schedules the shutdown this long after boot.
export const machineLifetime = 2 * 60 * 60;

/** Says so when selected machines shut down before a test of this length ends. The launch
 * request is a little earlier than boot, so the estimate errs on the short side. */
export function timeLimitWarning(launchedAt: number[], testSeconds: number, now: number): string {
  if (!launchedAt.length || !(testSeconds > 0)) return "";
  const left = Math.max(0, machineLifetime - (now - Math.min(...launchedAt)) / 1000);
  if (testSeconds <= left) return "";
  const minutes = Math.floor(left / 60);
  return `This test runs for ${formatDuration(testSeconds)}, but ` +
    (minutes ? `a selected AWS machine shuts down in about ${formatDuration(minutes * 60)}` : "a selected AWS machine is about to shut down") +
    ". Its results stop at that point. Use a shorter test or launch new machines.";
}

export type LaunchBatch = { count: number; ids: string[] | null };

type MachineState = { instance: string; waiting: boolean; stopping: boolean };

// Keep each launch separate from generators already running in this session.
export function startupProgress(
  batch: LaunchBatch,
  machines: Record<string, MachineState>,
  connected: (id: string) => boolean,
) {
  const members = batch.ids?.map((id) => machines[id]).filter(Boolean) ?? [];
  const ready = members.filter(
    (m) => !m.stopping && connected(m.instance),
  ).length;
  return {
    ready,
    total: batch.ids === null ? batch.count : members.length,
    complete: members.length > 0 && ready === members.length,
    stalled: members.some(
      (m) => !m.stopping && !m.waiting && !connected(m.instance),
    ),
  };
}

// A generator has an instance ID before it has a peer ID. Never use a
// placeholder ID as a selectable target or include it in allocation weights.
export function unregisteredMachines<T extends MachineState>(
  machines: Record<string, T>,
  registered: (id: string) => boolean,
) {
  return Object.values(machines).filter((m) => !registered(m.instance));
}
