import { test } from "node:test";
import assert from "node:assert/strict";
import {
  startupProgress,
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
