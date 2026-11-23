import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import test from "node:test";
import { runCommand } from "../src/lib/run-command.ts";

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
