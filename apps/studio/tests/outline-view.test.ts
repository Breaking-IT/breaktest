import test from "node:test";
import assert from "node:assert/strict";
import { typescriptOutline } from "../src/lib/typescript-plan.ts";
import { outlineView, hasSteps, CODE_ROW } from "../src/lib/outline-view.ts";
import { movable } from "../src/lib/outline-rules.ts";
import type { OutlineNode } from "../src/lib/backend.ts";

/** The project's outline with calls of its functions opened, as the project check does it
 *  (typescript-backend.ts), for one file. */
function project(text: string): OutlineNode[] {
  const outline = typescriptOutline(text).outline;
  const fragments = outline.filter((n) => n.kind === "fragment");
  const expand = (nodes: OutlineNode[], seen: Set<string>): OutlineNode[] => nodes.map((node) => {
    const target = node.kind === "call" && !seen.has(node.detail) ? fragments.find((f) => f.label === node.detail) : undefined;
    if (!target) return { ...node, children: expand(node.children, seen) };
    const qualify = (list: OutlineNode[]): OutlineNode[] => list.map((n) => ({ ...n, path: [...n.path, "@caller", "", ...node.path], children: qualify(n.children) }));
    return { ...node, children: qualify(expand(target.children, new Set([...seen, node.detail]))) };
  });
  return expand(outline, new Set());
}
const flowOf = (nodes: OutlineNode[]) => nodes.find((n) => n.kind === "flow")!;
/** A row as `kind label [via]`, and what is inside it, for comparing trees. */
type Shape = string | [string, Shape[]];
const shape = (node: OutlineNode): Shape => {
  const head = `${node.kind} ${node.label}${node.via ? ` [${node.via.join(" › ")}]` : ""}${node.quiet ? " (quiet)" : ""}`;
  return node.children.length && node.kind !== CODE_ROW ? [head, node.children.map(shape)] : node.kind === CODE_ROW ? `${head} ×${node.children.length}` : head;
};

const heavy = `import { flow } from "breaktest";
async function closeSocket(vu) {
  if (!vu.state.socket) return;
  try {
    await vu.udpReceive({ name: "Drain" });
  } catch (error) {
    console.log(String(error));
  }
  vu.state.socket = undefined;
}
async function lookupHost(vu, host) {
  const query = buildQuery(host);
  const reply = await vu.sample("Resolve host", async () => send(query));
  return reply;
}
async function register(vu) {
  const user = vu.state.user;
  if (!user) throw new Error("no user");
  const interval = Number(vu.state.interval);
  const delay = () => Math.max(1, interval - 5);
  await closeSocket(vu);
  const address = await lookupHost(vu, "registrar.example.test");
  const id = makeId();
  for (let i = 0; i < 3; i++) {
    await vu.udpSend({ name: "Register" });
    await vu.udpReceive({ name: "Registered" });
  }
}
export default flow({ name: "Heartbeat" }, async vu => {
  if (!vu.state.user) { vu.state.user = "u"; }
  const started = Date.now();
  await register(vu);
  await vu.sleep("1s");
});`;

test("the steps view gathers code, opens wrappers and lifts the samplers out of helpers", () => {
  const flow = flowOf(outlineView(project(heavy), "steps"));
  assert.deepEqual(flow.children.map(shape), [
    `${CODE_ROW} If !vu.state.user (quiet) ×2`,
    ["call register", [
      `${CODE_ROW} const user = vu.state.user; (quiet) ×4`,
      "udpReceive Drain [closeSocket › try]",
      "custom Resolve host [lookupHost]",
      "call makeId (quiet)",
      ["repeat For", ["udpSend Register", "udpReceive Registered"]],
    ]],
    "think Sleep",
  ]);
});

test("rows are the outline's own elements: a lifted sampler keeps its place in the code", () => {
  const raw = project(heavy);
  const flow = flowOf(outlineView(raw, "steps"));
  const drain = flow.children[1].children[1];
  const original = flowOf(raw).children[2].children[4].children[1].children[0].children[0];
  assert.equal(original.label, "Drain");
  assert.deepEqual(drain.path, original.path);
  // A row of code holds the statements it gathers, each one there to select.
  const code = flow.children[1].children[0];
  assert.deepEqual(code.children.map((n) => n.label), ["const user = vu.state.user;", "If !user", "Number", "const delay = () => Math.max(1, interval - 5);"]);
  assert.deepEqual(code.children[0].path, flowOf(raw).children[2].children[0].path);
});

test("the code view is the explorer as it was: every statement, code gathered in rows", () => {
  const flow = flowOf(outlineView(project(heavy), "code"));
  assert.deepEqual(flow.children.map((n) => `${n.kind} ${n.label}`), ["if If !vu.state.user", `${CODE_ROW} Custom code`, "call register", "think Sleep"]);
  assert.deepEqual(flow.children[2].children.map((n) => n.kind), [CODE_ROW, "if", CODE_ROW, "call", "call", CODE_ROW, "repeat"]);
  assert.equal(flow.children.some((n) => n.quiet || n.via), false);
});

test("a simple flow keeps its steps and shows its code as one quiet row", () => {
  const simple = `import { flow } from "breaktest";
export default flow({ name: "Shop" }, async vu => {
  await vu.get("/home", { name: "Home" });
  const token = vu.state.token;
  await vu.transaction("Buy", async () => {
    await vu.post("/cart", { name: "Add" });
    await vu.sleep("2s");
  });
});`;
  const flow = flowOf(outlineView(project(simple), "steps"));
  assert.deepEqual(flow.children.map(shape), ["request Home", "code const token = vu.state.token; (quiet)", ["transaction Buy", ["request Add", "think Sleep"]]]);
});

test("ifs and loops with samplers stay; a try around a step of the flow opens and the step can still move", () => {
  const text = `import { flow } from "breaktest";
export default flow({ name: "Branches" }, async vu => {
  if (vu.state.fresh) {
    await vu.get("/login", { name: "Login" });
  }
  if (vu.state.mode === "a") {
    await vu.get("/a", { name: "A" });
  } else {
    log("b");
  }
  try {
    prepare();
    await vu.get("/b", { name: "B" });
  } catch (error) {
    await vu.get("/fallback", { name: "Fallback" });
  } finally {
    cleanup();
  }
  if (vu.state.done) { finish(); }
});`;
  const raw = project(text);
  const flow = flowOf(outlineView(raw, "steps"));
  assert.deepEqual(flow.children.map(shape), [
    ["if If vu.state.fresh", ["request Login"]],
    ["if If vu.state.mode === \"a\"", [["group Then", ["request A"]], ["group Else", ["call log (quiet)"]]]],
    "call prepare (quiet)",
    "request B [try]",
    "request Fallback [catch]",
    `${CODE_ROW} Finally (quiet) ×2`,
  ]);
  const b = flow.children[3];
  assert.ok(movable(b));
  assert.deepEqual(b.path.slice(-3), ["2", "0", "1"]);
});

test("a step is anything but plain code", () => {
  const raw = flowOf(project(heavy));
  assert.equal(hasSteps(raw), true);
  assert.equal(hasSteps(raw.children[0]), false);
  assert.equal(hasSteps(raw.children[2]), true);
});

test("a commented-out statement shows as itself", () => {
  const text = `import { flow } from "breaktest";
export default flow({ name: "Off" }, async vu => {
  { // bt:off
    // await vu.get("/old", { name: "Old" });
  }
  setup();
  await vu.get("/new", { name: "New" });
});`;
  const flow = flowOf(outlineView(project(text), "steps"));
  assert.deepEqual(flow.children.map((n) => [n.kind, n.label, n.disabled ?? ""]), [["request", "Old", "step"], ["call", "setup", ""], ["request", "New", ""]]);
});
