import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { adminRequest, awsPolicy, machineName, machineTypes, policyText } from "../src/lib/aws-policy.ts";

const read = (path: string) => readFileSync(new URL("../src-tauri/src/" + path, import.meta.url), "utf8");
const cloud = read("cloud.rs").split("#[cfg(test)]\nmod tests")[0];
const marketplace = read("cloud/marketplace.rs").split("#[cfg(test)]")[0];
const actions = (withGroups: boolean) => awsPolicy(withGroups).Statement.flatMap(s => s.Action);
const pascal = (name: string) => name.replace(/(^|-)([a-z])/g, (_, _dash, letter) => letter.toUpperCase());

test("the policy allows every AWS call Studio makes, and no other EC2 action", () => {
  const calls = [...(cloud + marketplace).matchAll(/\.ec2\(\s*&\[\s*"([a-z-]+)"/g)].map(m => "ec2:" + pascal(m[1]));
  assert.ok(calls.includes("ec2:RunInstances") && calls.includes("ec2:DescribeImages"), String(calls));
  // Tagging at launch needs a permission of its own.
  assert.deepEqual([...new Set([...calls, "ec2:CreateTags"])].sort(),
    actions(true).filter(a => a.startsWith("ec2:")).filter((a, i, all) => all.indexOf(a) === i).sort());
  assert.match(marketplace, /"search-agreements"/);
  assert.ok(actions(false).includes("aws-marketplace:SearchAgreements"));
});

test("the policy's limits match what Studio launches", () => {
  assert.ok(cloud.includes(`"Key":"Name","Value":"${machineName}"`));
  assert.ok(cloud.includes(`matches!(size, ${machineTypes.map(t => `"${t}"`).join(" | ")})`));
});

test("creating security groups is optional, and the request asks for a group instead", () => {
  assert.ok(!actions(false).some(a => /SecurityGroup(Ingress)?$/.test(a)));
  assert.match(adminRequest(false), /TCP 7357 from my public IPv4/);
  assert.doesNotMatch(adminRequest(true), /Create a security group/);
  assert.ok(adminRequest(true).includes(policyText(true)));
  // IAM's limit for a managed policy, which does not count white space.
  assert.ok(JSON.stringify(awsPolicy(true)).length < 6144);
});
