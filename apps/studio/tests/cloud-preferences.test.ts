import { test } from "node:test";
import assert from "node:assert/strict";
import { groupKey, restoreGroup } from "../src/lib/cloud-preferences.ts";

test("group preferences stay within one connection, account, region and VPC", () => {
  const profile = { profile: "team" } as const;
  const scope = "us-east-1:123:vpc-a";
  const key = groupKey(profile, scope);
  assert.notEqual(key, groupKey({ ...profile, profile: "other" }, scope));
  assert.equal(key, 'bt-aws-group:["profile","team","us-east-1:123:vpc-a"]');
  for (const other of [
    "us-west-1:123:vpc-a",
    "us-east-1:456:vpc-a",
    "us-east-1:123:vpc-b",
  ]) {
    assert.notEqual(key, groupKey(profile, other));
  }
});

test("only restore a saved group while it is still eligible", () => {
  const group = { name: "workers", id: "sg-12345678", problem: null };
  assert.equal(restoreGroup([group], group.id), group.id);
  assert.equal(restoreGroup([group], ""), "");
  assert.equal(restoreGroup([group], "sg-00000000"), "");
  assert.equal(
    restoreGroup([{ ...group, problem: "missing rule" }], group.id),
    "",
  );
});
