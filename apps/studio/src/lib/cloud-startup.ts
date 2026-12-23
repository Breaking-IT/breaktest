export const awsLocation = (region: string) => "AWS · " + region;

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
