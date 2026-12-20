import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import test from "node:test";
import { generatorCommand, generatorTarget, runCommand } from "../src/lib/run-command.ts";

test("the terminal command passes literal project and run values to bt", {skip: process.platform === "win32"}, () => {
  const project = "/project's directory/plan.ts";
  const setup = {test: "Stress test", name: "-a $name", description: "line one\n'quoted' $(echo unexpected)"};
  const command = runCommand(project, setup, "stopTest", "", false);
  const result = spawnSync("sh", ["-c", "bt() { printf '%s\\0' \"$@\"; }\n" + command], {encoding:"utf8"});
  assert.equal(result.status, 0);
  assert.deepEqual(result.stdout.split("\0").slice(0,-1), ["run", project, "--test=" + setup.test, "--run-name=" + setup.name, "--description=" + setup.description, "--on-error=stopTest"]);
});

test("PowerShell doubles apostrophes and leaves plan defaults implicit", () => {
  assert.equal(runCommand("C:\\my project's", {test:"Smoke",name:"Smoke",description:""}, "plan", "", true),
    "bt run 'C:\\my project''s' --test='Smoke' --run-name='Smoke'");
});

test("generator command uses the selected port and passes the token as one literal argument", {skip: process.platform === "win32"}, () => {
  const token = "-a'b $example $(echo unexpected)";
  const target = generatorTarget("127.0.0.1:7359", "127.0.0.1:7357");
  assert.equal(target.loopback, true);
  const command = generatorCommand(target.host, target.port, false, token, false);
  const result = spawnSync("sh", ["-c", "bt() { printf '%s\\0' \"$@\"; }\n" + command], {encoding:"utf8"});
  assert.equal(result.status, 0);
  assert.deepEqual(result.stdout.split("\0").slice(0,-1), ["load-generator", "--connect", "ws://127.0.0.1:7359", "--token=" + token]);
});

test("generator command keeps TLS names and quotes tokens for PowerShell", () => {
  const target = generatorTarget("10.0.0.2:7360", "controller.example.net:7357");
  assert.equal(generatorCommand(target.host, target.port, true, "it's-secret", true),
    "bt load-generator --connect 'wss://controller.example.net:7360' --token='it''s-secret'");
});

test("wildcard listeners suggest the controller hostname and allow IPv6", () => {
  for (const address of ["0.0.0.0:7358", "[::]:7358"]) {
    const target = generatorTarget(address, address, "worker.local");
    assert.equal(target.wildcard, true);
    assert.equal(target.host, "worker.local");
    assert.equal(generatorCommand("2001:db8::1", target.port, false, "example", false),
      "bt load-generator --connect 'ws://[2001:db8::1]:7358' --token='example'");
  }
  for(const host of ["", "0.0.0.0", "[::]", "example:42", "a@b", "ws://host"]) {
    assert.equal(generatorCommand(host, "7357", false, "test", false), "");
  }
});
