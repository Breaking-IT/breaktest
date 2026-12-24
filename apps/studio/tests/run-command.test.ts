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

test("distributed command preserves selections, weights and routing without credentials", {skip: process.platform === "win32"}, () => {
  const fleet = {
    options: {
      targets: {local:{weight:1,location:""}, a:{weight:0.25,location:"O'Hare"}, b:{weight:2,location:"Dublin"}},
      inactive: {ignored:{weight:4,location:""}},
      assign: {"flows:0":["a","local"]},
      csv: {"data/users.csv":{split:true,shuffle:true}},
    },
    peers: {local:{connection:"local"}, a:{connection:"first"}, b:{connection:"incoming"}},
    settings: {shared:"shared-value", outgoing:[{label:"first",url:"wss://host:7357",token:"private-token",proxy:"private-proxy"}]},
    listenAddress:"127.0.0.1:7360",
  };
  const make = () => runCommand(".", {test:"Smoke",name:"Smoke",description:""}, "plan", "private-proxy", false, fleet);
  const command = make();
  assert.doesNotMatch(command,/shared-value|private-token|private-proxy|ignored/);
  const result = spawnSync("sh", ["-c", "bt() { printf '%s\\0' \"$@\"; }\n" + command], {encoding:"utf8"});
  assert.equal(result.status,0);
  const args=result.stdout.split("\0");
  assert.ok(args.includes("--lg-studio"));
  assert.ok(args.includes("--lg-listen=127.0.0.1:7360"));
  assert.ok(args.includes("--lg-wait=1"));
  const value=JSON.parse(args.find(a=>a.startsWith("--lg-config="))!.slice("--lg-config=".length));
  assert.deepEqual(value,{
    generators:[{id:"local",url:"local",weight:1},{id:"a",url:"wss://host:7357",weight:0.25,location:"O'Hare"},{id:"b",url:"incoming",weight:2,location:"Dublin"}],
    assign:fleet.options.assign,csv:fleet.options.csv,
  });
  fleet.settings.outgoing[0].url="wss://host:7357/path?token=hidden";
  assert.doesNotMatch(make(),/hidden/);
  assert.match(make(),/studio:first/);
  fleet.settings.outgoing=[];
  assert.throws(make,/Reconnect a/);
});

test("AWS generators, whose keys only Studio has, are named instead of asking to reconnect", () => {
  const fleet = {
    options: { targets: { "ip-1": { weight: 1, location: "" } }, inactive: {}, assign: {}, csv: {} },
    peers: { "ip-1": { connection: "i-1" } },
    settings: { outgoing: [] }, listenAddress: "", cloud: { machines: { "i-1": {} } },
  };
  assert.throws(() => runCommand(".", { test: "t", name: "t", description: "" }, "plan", "", false, fleet),
    /only from Studio.*Deselect ip-1/);
});

test("saving failed response bodies is opt-in for a local run", () => {
  const setup = { test: "load", name: "Load", description: "" };
  const usual = runCommand(".", setup, "plan", "", false);
  assert.doesNotMatch(usual, /--db-response-bodies/);
  assert.equal(runCommand(".", setup, "plan", "", false, undefined, true), usual + " --db-response-bodies");
});
