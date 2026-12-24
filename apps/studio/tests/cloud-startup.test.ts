import { test } from "node:test";
import assert from "node:assert/strict";
import {
  startupProgress,
  timeLimitWarning,
  unregisteredMachines,
} from "../src/lib/cloud-startup.ts";

const machine = (instance: string) => ({
  instance,
  waiting: true,
  stopping: false,
});
const machines = { a: machine("a"), b: machine("b"), older: machine("older") };
const batch = { count: 2, ids: ["a", "b"] };

test("startup counts only the current batch, even when other machines are connected", () => {
  const launching = startupProgress(
    { count: 2, ids: null },
    machines,
    () => true,
  );
  assert.deepEqual(launching, {
    ready: 0,
    total: 2,
    complete: false,
    stalled: false,
  });
  const first = startupProgress(batch, machines, (id) => id !== "b");
  assert.deepEqual(first, {
    ready: 1,
    total: 2,
    complete: false,
    stalled: false,
  });
  assert.equal(startupProgress(batch, machines, () => true).complete, true);
});

test("an offline or terminating generator cannot finish startup", () => {
  const failed = { ...machines, b: { ...machines.b, waiting: false } };
  assert.equal(
    startupProgress(batch, failed, (id) => id === "a").stalled,
    true,
  );
  const stopping = { ...machines, b: { ...machines.b, stopping: true } };
  assert.equal(startupProgress(batch, stopping, () => true).complete, false);
  assert.equal(startupProgress(batch, { a: machines.a }, () => true).total, 1);
  assert.equal(startupProgress(batch, {}, () => true).complete, false);
});

test("pending rows disappear when a live or previously registered generator represents the instance", () => {
  assert.deepEqual(
    unregisteredMachines(machines, (id) => id !== "b"),
    [machines.b],
  );
  assert.deepEqual(
    unregisteredMachines(machines, () => true),
    [],
  );
});

test("a test that outlasts a selected machine is announced, one that fits is not", () => {
  const now = 10_000_000, minutes = 60_000;
  assert.equal(timeLimitWarning([], 9 * 3600, now), "");
  assert.equal(timeLimitWarning([now], 0, now), "");
  assert.equal(timeLimitWarning([now], 7200, now), "");
  assert.match(timeLimitWarning([now], 7201, now), /shuts down in about 2h/);
  // The oldest selected machine decides.
  const older = now - 100 * minutes;
  assert.equal(timeLimitWarning([now, older], 20 * 60, now), "");
  assert.match(timeLimitWarning([now, older], 30 * 60, now), /runs for 30m.*about 20m/);
  assert.match(timeLimitWarning([now - 130 * minutes], 60, now), /about to shut down/);
});
