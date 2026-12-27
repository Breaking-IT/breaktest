import { test } from "node:test";
import assert from "node:assert/strict";
import {
  ensureRunTarget,
  aliasRange,
  pruneSources,
  needsController,
  toggleRunTargets,
  loadShares,
  parseWeight,
  locationGroups,
  generatorIPs,
  endpointProblem,
  generatorAddress,
  generatorAddresses,
  assignmentMembers,
  groupSelection,
  projectError,
  readOptions,
  selectTarget,
} from "../src/lib/generator-selection.ts";

test("disabled legacy selections retain inactive fractional weights", () => {
  const prior = { targets: { one: { weight: 0.125, location: "Amsterdam" } } };
  const options = readOptions(JSON.stringify({ ...prior, enabled: false }));
  assert.deepEqual(options.targets, {});
  selectTarget(options, "one", true);
  assert.deepEqual(options.targets, prior.targets);
  assert.deepEqual(readOptions(JSON.stringify(options)).targets, prior.targets);
  assert.deepEqual(
    readOptions(JSON.stringify({ ...prior, enabled: true })).targets,
    prior.targets,
  );
});

test("deselecting a worker leaves manual assignments explicit and preserves its settings", () => {
  const options = readOptions(null);
  selectTarget(options, "one", true, "Amsterdam");
  selectTarget(options, "two", true);
  options.targets.one.weight = 1.5;
  options.assign = { "flows:0": ["one", "two"], "setup:0": ["one"] };
  selectTarget(options, "one", false);
  assert.deepEqual(options.assign, { "flows:0": ["two"], "setup:0": [] });
  assert.deepEqual(Object.keys(options.targets), ["two"]);
  selectTarget(options, "one", true);
  assert.deepEqual(options.targets.one, { weight: 1.5, location: "Amsterdam" });
});

test("unresolved imports name the missing file and the importing config", () => {
  for (const root of ["/Users/example/project/", "C:\\work\\project\\"]) {
    const message = projectError(
      `${root}breaktest.config.ts:0:0: error: cannot resolve local import "./flows/main" [ts-import]`,
    );
    assert.match(message, /Cannot find \.\/flows\/main\./);
    assert.ok(message.includes("breaktest.config.ts"));
    assert.ok(!message.includes(root));
  }
  assert.equal(projectError("Unexpected error"), "Unexpected error");
});

test("locations use test overrides, fall back to reported locations and group missing locations last", () => {
  const options = readOptions(null);
  selectTarget(options, "one", true, " Amsterdam ");
  selectTarget(options, "two", true, "  ");
  selectTarget(options, "three", true, "Dublin");
  selectTarget(options, "three", false);
  const names: Record<string, string> = {
    one: "Paris",
    two: "Amsterdam",
    local: "Local",
  };
  const groups = locationGroups(
    ["local", "one", "three", "two", "unknown"],
    options,
    (id) => names[id],
  );
  assert.deepEqual(groups, [
    ["Amsterdam", ["one", "two"]],
    ["Dublin", ["three"]],
    ["Local", ["local"]],
    ["", ["unknown"]],
  ]);
  assert.deepEqual(Object.keys(options.targets), ["one", "two"]);
});

test("fractional shares update across locations and normalize within each flow", () => {
  const { targets } = readOptions(null);
  targets.a = { weight: 0.5, location: "Dublin" };
  targets.b = { weight: 1, location: "Dublin" };
  targets.c = { weight: 1.5, location: "Paris" };
  const all = Object.keys(targets);
  assert.deepEqual(
    [...loadShares(all, targets).values()],
    ["16.67%", "33.33%", "50%"],
  );
  assert.deepEqual(
    [...loadShares(["a", "c"], targets).values()],
    ["25%", "75%"],
  );
  targets.a.weight = 1.5;
  assert.equal(loadShares(all, targets).get("a"), "37.5%");
  assert.equal(loadShares(["b"], targets).get("b"), "100%");
});

test("invalid pools do not show percentages while a weight is being edited", () => {
  const { targets } = readOptions(null);
  targets.a = { weight: 1, location: "" };
  for (const weight of [0, -1, NaN, Infinity]) {
    targets.b = { weight, location: "" };
    assert.equal(loadShares(["a", "b"], targets).size, 0);
    assert.equal(loadShares(["a"], targets).get("a"), "100%");
  }
  assert.equal(loadShares(["missing"], targets).size, 0);
});

test("location selection skips busy and offline peers and lets stale selections be cleared", () => {
  const peers = { a: {}, b: {}, c: { busy: true } };
  const names = ["a", "b", "c", "offline"];
  const options = readOptions(null);
  selectTarget(options, "a", true);
  assert.deepEqual(groupSelection(names, options.targets, peers), {
    count: 1, available: ["a", "b"], all: false, partial: true,
  });
  selectTarget(options, "b", true);
  assert.equal(groupSelection(names, options.targets, peers).all, true);
  selectTarget(options, "offline", true);
  assert.equal(groupSelection(["offline"], options.targets, peers).all, true);
  assert.equal(groupSelection(["c"], options.targets, peers).all, false);
});

test("sharing IPs skips local, missing and duplicate addresses and keeps IPv6 intact", () => {
  assert.equal(generatorIPs(["local", "a", "b", "c", "offline"], {
    local: { ip: "127.0.0.1" }, a: { ip: "10.1.1.2" },
    b: { ip: "10.1.1.2" }, c: { ip: "2001:db8::1" },
  }), "10.1.1.2\n2001:db8::1");
});

test("generator forms only accept WebSocket endpoints and optional HTTP proxies", () => {
  assert.equal(endpointProblem("ws://[::1]:7357", ""), "");
  assert.equal(endpointProblem("wss://workers.example/a", "http://proxy:8123"), "");
  for (const input of ["", "http://host", "ws://", "wss://user:pass@host", "ws://host/#frag"])
    assert.match(endpointProblem(input, ""), /ws:\/\//);
  for (const proxy of ["host", "https://proxy:8080"])
    assert.match(endpointProblem("ws://host", proxy), /HTTP proxy/);
});

test("generator hosts use 7357, honor pasted schemes and preserve saved URLs", () => {
  assert.equal(generatorAddress("10.0.0.1",false).url,"ws://10.0.0.1:7357");
  assert.equal(generatorAddress("worker:7359",true).url,"wss://worker:7359");
  assert.deepEqual(generatorAddress("wss://worker/path",false),{host:"worker/path",tls:true,url:"wss://worker:7357/path"});
  assert.equal(generatorAddress("ws://[::1]:80",true).url,"ws://[::1]:80");
  assert.equal(generatorAddress("wss://host",false,true).url,"wss://host:443");
  for (const host of ["http://host", "a:bad", "host:65536","", "x@y"])
    assert.ok(endpointProblem(generatorAddress(host,false).url,""));
});

test("one thousand generators can be assigned independently across ten flows", () => {
  const ids = Array.from({length:1000}, (_,n)=>"lg-"+n);
  const assign = {"flows:5": ids.slice(0,200), "flows:9":[]};
  for(let n=0;n<10;n++)
    assert.equal(assignmentMembers("flows:"+n,ids,assign).length,n===5?200:n===9?0:1000);
  assert.deepEqual(assignmentMembers("setup:0",ids,assign),["lg-0"]);
  assert.deepEqual(assignmentMembers("teardown:0",ids,assign),["lg-0"]);
});

test("weight input accepts either decimal separator and rejects incomplete or ambiguous values", () => {
  for (const text of ["0.25", "0,25", ".25", ",25", " 0,25 "])
    assert.equal(parseWeight(text), 0.25);
  assert.equal(parseWeight("12,50"), 12.5);
  for (const text of ["", "0", "0,", ".", "-1", "1,2.3", "1,2,3", "Infinity"])
    assert.equal(parseWeight(text), undefined);
});

test("the controller listener cannot be added as a generator", () => {
  for (const host of ["127.0.0.1", "localhost", "[::1]"])
    assert.match(endpointProblem("ws://" + host + ":7357", "", "127.0.0.1:7357"), /controller/);
  assert.match(endpointProblem("ws://localhost:7359", "", "0.0.0.0:7359"), /controller/);
  assert.equal(endpointProblem("ws://localhost:7358", "", "127.0.0.1:7357"), "");
  assert.equal(endpointProblem("ws://remote:7357", "", "127.0.0.1:7357"), "");
});

test("bulk entry expands small IPv4 networks, normalizes and deduplicates endpoints", () => {
  const result = generatorAddresses("192.0.2.5/30, 192.0.2.7:7357;\r\n192.0.2.8/31:7360\nserver;wss://secure;192.0.2.1/32",false);
  assert.equal(result.problem, "");
  assert.deepEqual(result.urls, [
    ...[4,5,6,7].map(n => `ws://192.0.2.${n}:7357`),
    "ws://192.0.2.8:7360", "ws://192.0.2.9:7360",
    "ws://server:7357", "wss://secure:7357", "ws://192.0.2.1:7357"
  ]);
  assert.equal(generatorAddresses("192.0.2.255/29", true).urls[0], "wss://192.0.2.248:7357");
  assert.equal(generatorAddresses("192.0.2.255/29", true).urls.length, 8);
  assert.deepEqual(generatorAddresses("wss://192.0.2.1/ws;wss://192.0.2.2/", false).urls,
    ["wss://192.0.2.1:7357/ws", "wss://192.0.2.2:7357/"]);
});

test("reject the entire list on unsupported ranges, bad addresses or the controller", () => {
  for (const value of ["192.0.2.1/28","192.0.2.1/0","192.0.2.1/33","192.0.2.1/","300.0.0.1/29","[::1]/32","localhost:7357"]) {
    const result = generatorAddresses("host;"+value, false, "", "127.0.0.1:7357");
    assert.match(result.problem, /Entry 2/);
    assert.deepEqual(result.urls, []);
  }
});

test("Run defaults to local and respects saved remote selections", () => {
  for (const saved of [null, '{}', '{"targets":{}}', '{"enabled":false,"targets":{"one":{}}}']) {
    const options = readOptions(saved);
    ensureRunTarget(options);
    assert.deepEqual(options.targets, { local: { weight: 1, location: "" } });
  }
  const options = readOptions('{"targets":{"one":{"weight":2,"location":"Paris"}}}');
  ensureRunTarget(options);
  assert.deepEqual(Object.keys(options.targets), ["one"]);
});

test("clearing a group keeps local assignments and clearing the last remote restores local settings", () => {
  const options = readOptions(null);
  toggleRunTargets(options, ["one", "local"], true, {});
  options.targets.local.weight = 2;
  options.assign = { "flows:0": ["local", "one"] };
  toggleRunTargets(options, ["local", "one"], false, {});
  assert.deepEqual(options.assign["flows:0"], ["local"]);
  assert.deepEqual(Object.keys(options.targets), ["local"]);
  toggleRunTargets(options, ["one"], true, {});
  toggleRunTargets(options, ["local"], false, {});
  assert.deepEqual(Object.keys(options.targets), ["one"]);
  toggleRunTargets(options, ["one"], false, {});
  assert.deepEqual(options.targets, { local: { weight: 2, location: "" } });
});

test("only a generator besides this computer needs the controller", () => {
  const options = readOptions(null);
  ensureRunTarget(options);
  assert.equal(needsController(options), false);
  toggleRunTargets(options, ["one"], true, {});
  assert.equal(needsController(options), true);
  toggleRunTargets(options, ["local"], false, {});
  assert.equal(needsController(options), true);
  // The flow was assigned to the remote alone: back on this computer nothing asks for its review.
  options.assign = { "flows:0": ["one"] };
  toggleRunTargets(options, ["one"], false, {});
  assert.deepEqual(Object.keys(options.targets), ["local"]);
  assert.equal(needsController(options), false);
});

test("source IPs follow the generator through deselection and local runs", () => {
  const options = readOptions(null);
  ensureRunTarget(options);
  assert.equal(needsController(options), false);
  options.targets.local.sourceIps = ["127.0.0.1", "::1"];
  assert.equal(needsController(options), true);
  selectTarget(options, "local", false);
  const restored = readOptions(JSON.stringify(options));
  selectTarget(restored, "local", true);
  assert.deepEqual(restored.targets.local.sourceIps, ["127.0.0.1", "::1"]);
  restored.targets.local.sourceIps = [];
  assert.equal(needsController(restored), false);
});

test("alias ranges produce only validated command arguments", () => {
  const range = aliasRange("en0", "192.0.2.254", 3);
  assert.deepEqual(range?.ips, ["192.0.2.254", "192.0.2.255", "192.0.3.0"]);
  assert.equal(range?.command, "sudo bt network-helper --interface en0 --start 192.0.2.254 --count 3 --apply");
  for (const name of ["-a", "en0; exit", "en0\nfoo", "$(id)"])
    assert.equal(aliasRange(name, "192.0.2.1", 1), undefined);
  for (const address of ["192.0.256.1", "192.0.2.01", "192.0.2.1; exit", "224.0.0.1"])
    assert.equal(aliasRange("en0", address, 1), undefined);
  for (const count of [0, -1, 0.5, 1025])
    assert.equal(aliasRange("en0", "192.0.2.1", count), undefined);
});

test("refresh drops stale sources from active and inactive selections without clearing offline peers", () => {
  const options = readOptions(null);
  for (const id of ["local", "remote", "offline"]) {
    selectTarget(options, id, true);
    options.targets[id].sourceIps = ["192.0.2.1", "192.0.2.2"];
  }
  selectTarget(options, "remote", false);
  selectTarget(options, "offline", false);
  const peers = {local:{interfaces:{en0:["192.0.2.1"]}}, remote:{interfaces:{}}};
  assert.equal(pruneSources(options, peers), true);
  assert.deepEqual(options.targets.local.sourceIps, ["192.0.2.1"]);
  assert.equal(options.inactive.remote.sourceIps, undefined);
  assert.deepEqual(options.inactive.offline.sourceIps, ["192.0.2.1", "192.0.2.2"]);
  assert.equal(pruneSources(options, peers), false);
  assert.equal(pruneSources(options, {local:{interfaces:{}}}), true);
  assert.equal(needsController(options), false);
  assert.equal(pruneSources(options, peers), false);
});
