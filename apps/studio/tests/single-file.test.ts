import test from "node:test";
import assert from "node:assert/strict";
import { singleFileProject, suggestedFileName } from "../src/lib/single-file.ts";
import { newTypeScriptProject, starterFlow } from "../src/lib/new-project.ts";
import { typescriptOutline } from "../src/lib/typescript-plan.ts";

const CONFIG = "breaktest.config.ts";
/** A project with what merging modules has to get right: two modules that declare the same
 *  names, imports under another name, a module imported whole, re-exports, a default export
 *  without a name, several flows in one module, and a configuration kept in a constant. */
const project: Record<string, string> = {
  "": `import { defineProject, env } from "breaktest";
import login, { logout as signOut } from "./flows/session";
import { search, admin } from "./flows/search";
import * as shared from "./shared/headers";
import "./flows/extra";

const baseUrl = env("BASE_URL", "http://localhost:8080");
const headers = { ...shared.common, "X-Project": "tricky" };

const project = defineProject({
    name: "Tricky",
    assets: ["data/extra.json"],
    profiles: {
        local: { http: { baseUrl }, headers, files: ["data/users.csv", { file: "data/accounts.csv", sharing: "all" }] },
        acc: { default: true, http: { baseUrl: "https://acc.example" }, headers: shared.common },
    },
    tests: {
        smoke: { duration: "1m", flows: [{ flow: login, loops: 1 }, { flow: search, loops: 1 }], setup: [admin], teardown: [signOut] },
        peak: {
            duration: "5m",
            profile: "acc",
            flows: [
                { flow: search, stages: [{ users: 5, ramp: "1m" }] },
                { flow: signOut, loops: 2 }
            ],
        },
        adminOnly: { duration: "1m", flows: [{ flow: admin, loops: 1 }] },
        mixed: { duration: "1m", flows: [login, search].map((flow) => ({ flow, loops: 1 })) },
    },
});
export default project;
`,
  "flows/session.ts": `import { flow, type VU } from "breaktest";
import { common as headers, withAuth } from "../shared/headers";
import pause, { jitter } from "../shared/pause";

const path = "/login";

async function open(vu: VU) {
    await vu.get(path, { headers });
}

export default flow({ name: "Login", profile: "local" }, async (vu) => {
    await open(vu);
    await pause(vu);
    await vu.post(path, { headers: withAuth("x"), form: { user: vu.vars.user } });
});

export const logout = flow({ name: "Logout" }, async (vu) => {
    const headers = { Accept: "text/html" };
    await vu.get("/logout", { headers });
    await vu.sleep(jitter());
});
`,
  "flows/search.ts": `import { csv, flow } from "breaktest";
import { common, withAuth as auth } from "../shared";

const path = "/search";
const terms = csv<{ term: string }>("data/terms.csv");
const headers = { ...common, "X-Search": "1" };

export const search = flow({ name: "Search" }, async (vu) => {
    const { term } = terms.next(vu);
    await vu.get(path, { headers, query: { term } });
});

export const admin = flow({ name: "Admin" }, async (vu) => {
    await vu.get("/admin", { headers: auth("root") });
});
`,
  "flows/extra.ts": `import { flow } from "breaktest";
export default flow({ name: "Extra" }, async (vu) => { await vu.get("/extra"); });
`,
  "shared/headers.ts": `export const common = { Accept: "application/json" } as const;
type Token = string;
/** Headers with a bearer token. */
export function withAuth(token: Token) {
    return { ...common, Authorization: \`Bearer \${token}\` };
}
export const unused = 1;
`,
  "shared/index.ts": `export { common, withAuth } from "./headers";
export * from "./pause";
`,
  "shared/pause.ts": `import type { VU } from "breaktest";
const base = 2;
export function jitter(): string { return \`\${base + Math.random()}s\`; } // seconds
export default async function (vu: VU) {
    await vu.sleep(jitter());
}
`,
};
const LOGIN = "flows/session.ts#default", LOGOUT = "flows/session.ts#logout", SEARCH = "flows/search.ts#search", ADMIN = "flows/search.ts#admin", EXTRA = "flows/extra.ts#default";

/** The file parses, and Studio reads these flows, profiles and tests from it. */
function outlineOf(text: string) {
  const checked = typescriptOutline(text, "exported.ts");
  assert.deepEqual(checked.diagnostics, []);
  const of = (kind: string) => checked.outline.filter((n) => n.kind === kind).map((n) => n.label);
  return { flows: of("flow"), profiles: of("profile"), tests: of("test"), defaults: checked.outline.filter((n) => n.kind === "profile" && n.detail === "default").map((n) => n.label) };
}

test("a starter project becomes the single-file plan Studio starts one with", () => {
  const read = singleFileProject({ "": newTypeScriptProject("Shop"), "flows/main.ts": starterFlow }, CONFIG);
  assert.deepEqual(read.flows, [{ id: "flows/main.ts#default", file: "flows/main.ts", exportName: "default", name: "Main", profile: null }]);
  assert.deepEqual(read.profiles, [{ name: "local", isDefault: true }]);
  assert.equal(read.defaultProfile, "local");
  assert.deepEqual(read.testsFor(["flows/main.ts#default"]), [{ name: "smoke", profile: null, without: [] }]);
  const built = read.build({ flows: ["flows/main.ts#default"], profile: "local", tests: ["smoke"] });
  assert.deepEqual(built.dataFiles, []);
  assert.deepEqual(built.notes, []);
  assert.match(built.text, /^import \{ defineProject, flow \} from "breaktest";\n\nexport const main = flow\(\{ name: "Main" \}, async \(vu\) => \{\n {4}await vu\.get\("\/"\);\n\}\);\n\nexport default defineProject\(\{/);
  assert.ok(!built.text.includes("./flows/main"));
  assert.match(built.text, /flow: main,/);
  assert.deepEqual(outlineOf(built.text), { flows: ["Main"], profiles: ["local"], tests: ["smoke"], defaults: ["local"] });
  // The file is a project of its own: it can be exported from again.
  assert.deepEqual(singleFileProject({ "": built.text }, "main.ts").flows.map((f) => f.id), ["#main"]);
});

test("the flows, profiles and tests of a project are offered", () => {
  const read = singleFileProject(project, CONFIG);
  assert.equal(read.name, "Tricky");
  assert.deepEqual(read.flows.map((f) => [f.id, f.name, f.profile]), [[LOGIN, "Login", "local"], [LOGOUT, "Logout", null], [SEARCH, "Search", null], [ADMIN, "Admin", null], [EXTRA, "Extra", null]]);
  assert.deepEqual(read.profiles, [{ name: "local", isDefault: false }, { name: "acc", isDefault: true }]);
  assert.equal(read.defaultProfile, "acc");
  assert.deepEqual(read.testsFor(read.flows.map((f) => f.id)).map((t) => t.name), ["smoke", "peak", "adminOnly", "mixed"]);
  // Only the tests that run a chosen flow, with what they lose.
  assert.deepEqual(read.testsFor([SEARCH]), [
    { name: "smoke", profile: null, without: ["Login", "Admin", "Logout"] },
    { name: "peak", profile: "acc", without: ["Logout"] },
    { name: "mixed", profile: null, without: [], blocked: "uses Login in code that cannot be left out" },
  ]);
  // A flow that only sets a test up does not make the test one that runs it.
  assert.deepEqual(read.testsFor([ADMIN]).map((t) => t.name), ["adminOnly"]);
  assert.deepEqual(read.testsFor([EXTRA]), []);
});

test("every flow with the default profile: modules merged in the order they load", () => {
  const read = singleFileProject(project, CONFIG);
  const flows = read.flows.map((f) => f.id);
  const built = read.build({ flows, profile: "acc", tests: ["smoke", "peak", "adminOnly", "mixed"] });
  const text = built.text;
  assert.match(text, /^\/\/ Reads data\/terms\.csv and data\/extra\.json, which are not part of this file: keep them beside this file, at those paths\.\nimport \{ csv, defineProject, flow, type VU \} from "breaktest";\n\n/);
  assert.equal(text.match(/^import /gm)?.length, 1);
  assert.ok(!/^export \{|^export \*/m.test(text));
  // A declaration comes before what uses it, as the modules load.
  const at = (piece: string) => { const i = text.indexOf(piece); assert.ok(i >= 0, piece); return i; };
  assert.ok(at("const common = ") < at("function withAuth(") && at("function withAuth(") < at("const base = 2;") && at("const base = 2;") < at("export const login = flow("));
  assert.ok(at("export const login = flow(") < at("export const logout = flow(") && at("export const logout = flow(") < at("export const search = flow(") && at("export const admin = flow(") < at("export const extra = flow("));
  assert.ok(at("export const extra = flow(") < at("const project = defineProject("));
  assert.ok(text.endsWith("export default project;\n"));
  // A default export without a name gets the name it is imported under; its comment stays.
  assert.match(text, /function jitter\(\): string \{ return `\$\{base \+ Math\.random\(\)\}s`; \} \/\/ seconds\nasync function pause\(vu: VU\) \{/);
  assert.match(text, /\/\*\* Headers with a bearer token\. \*\/\nfunction withAuth\(token: Token\)/);
  // `import { common as headers }` and `{ headers }`: the name itself, written out.
  assert.match(text, /await vu\.get\(path, \{ headers: common \}\);/);
  // The second module to declare `path` gets another name; `headers` stays its own, and a
  // local `headers` is left alone.
  assert.match(text, /const searchPath = "\/search";/);
  assert.match(text, /await vu\.get\(searchPath, \{ headers, query: \{ term \} \}\);/);
  assert.match(text, /const headers = \{ Accept: "text\/html" \};\n {4}await vu\.get\("\/logout", \{ headers \}\);/);
  assert.match(text, /headers: withAuth\("root"\)/);
  // `shared.common` of `import * as shared`.
  assert.match(text, /acc: \{ default: true, http: \{ baseUrl: "https:\/\/acc\.example" \}, headers: common \},\n {4}\},/);
  // What only the other profile used stays behind, as does what nothing uses.
  for (const gone of ["local:", "baseUrl = env", "X-Project", "unused", "shared.", "signOut", "auth("]) assert.ok(!text.includes(gone), gone);
  assert.match(text, /teardown: \[logout\]/);
  assert.match(text, /export const login = flow\(\{ name: "Login" \}, async/);
  assert.deepEqual(built.dataFiles, ["data/terms.csv", "data/extra.json"]);
  assert.deepEqual(built.notes, [
    "Flow Login named the profile local; in the file it runs with acc.",
    "`path` of flows/search.ts is `searchPath` in the file: another module has the same name.",
  ]);
  assert.deepEqual(outlineOf(text), { flows: ["Login", "Logout", "Search", "Admin", "Extra"], profiles: ["acc"], tests: ["smoke", "peak", "adminOnly", "mixed"], defaults: ["acc"] });
});

test("some flows with another profile: the tests lose what is not chosen", () => {
  const read = singleFileProject(project, CONFIG);
  const built = read.build({ flows: [LOGIN, SEARCH], profile: "local", tests: ["smoke", "peak", "mixed", "adminOnly"] });
  const text = built.text;
  for (const gone of ["logout", "Logout", "admin", "Admin", "Extra", "acc:", "acc.example"]) assert.ok(!text.includes(gone), gone);
  // The profile is the file's default; a name of the configuration that another module also
  // declares is renamed where it is used.
  assert.match(text, /const baseUrl = env\("BASE_URL", "http:\/\/localhost:8080"\);\nconst projectHeaders = \{ \.\.\.common, "X-Project": "tricky" \};/);
  assert.match(text, /profiles: \{\n {8}local: \{ default: true, http: \{ baseUrl \}, headers: projectHeaders, files: \["data\/users\.csv", \{ file: "data\/accounts\.csv", sharing: "all" \}\] \},\n {4}\},/);
  // Setup and teardown lists with nothing left are not written; the last workload keeps no comma.
  assert.match(text, /smoke: \{ duration: "1m", flows: \[\{ flow: login, loops: 1 \}, \{ flow: search, loops: 1 \}\] \},/);
  assert.match(text, /peak: \{\n {12}duration: "5m",\n {12}flows: \[\n {16}\{ flow: search, stages: \[\{ users: 5, ramp: "1m" \}\] \}\n {12}\],\n {8}\},/);
  assert.match(text, /mixed: \{ duration: "1m", flows: \[login, search\]\.map/);
  // The flow keeps the profile it names when that is the file's.
  assert.match(text, /export const login = flow\(\{ name: "Login", profile: "local" \}, async/);
  assert.match(text, /^import \{ csv, defineProject, env, flow, type VU \} from "breaktest";$/m);
  assert.deepEqual(built.dataFiles, ["data/terms.csv", "data/extra.json", "data/users.csv", "data/accounts.csv"]);
  assert.deepEqual(built.notes, [
    "Test smoke is exported without Admin and Logout.",
    "Test peak is exported without Logout.",
    "Test peak named the profile acc; in the file it runs with local.",
    "`path` of flows/search.ts is `searchPath` in the file: another module has the same name.",
    "`headers` of breaktest.config.ts is `projectHeaders` in the file: another module has the same name.",
  ]);
  assert.deepEqual(outlineOf(text), { flows: ["Login", "Search"], profiles: ["local"], tests: ["smoke", "peak", "mixed"], defaults: ["local"] });
});

test("one flow without tests, and a test that cannot lose a flow is not exported", () => {
  const read = singleFileProject(project, CONFIG);
  const built = read.build({ flows: [SEARCH], profile: "acc", tests: ["mixed"] });
  assert.match(built.text, /tests: \{\},/);
  assert.ok(!built.text.includes("login"));
  assert.deepEqual(outlineOf(built.text), { flows: ["Search"], profiles: ["acc"], tests: [], defaults: ["acc"] });
  assert.throws(() => read.build({ flows: [], profile: "acc", tests: [] }), /Choose at least one flow\./);
  assert.throws(() => read.build({ flows: ["nowhere.ts#default"], profile: "acc", tests: [] }), /Choose at least one flow\./);
});

test("a name is not written where it would read as something else", () => {
  const read = singleFileProject({
    "": `import { defineProject } from "breaktest";
import a from "./a";
import b from "./b";
export default defineProject({ name: "Names", tests: { smoke: { duration: "1m", flows: [{ flow: a, loops: 1 }, { flow: b, loops: 1 }] } } });
`,
    "a.ts": `import { flow } from "breaktest";
export const limit = 3;
export const URL = "http://localhost";
export default flow({ name: "A" }, async (vu) => { await vu.get(URL, { query: { limit: String(limit) } }); });
`,
    "b.ts": `import { flow } from "breaktest";
import { limit as most } from "./a";
export default flow({ name: "B" }, async (vu) => {
    const limit = 1;
    const target = new URL("/b", "http://localhost");
    await vu.get(target.href, { query: { limit: String(limit + most) } });
});
`,
  }, CONFIG);
  const text = read.build({ flows: ["a.ts#default", "b.ts#default"], profile: null, tests: ["smoke"] }).text;
  // `limit` of a.ts would be the local `limit` inside the flow of b.ts; the global `URL` that
  // b.ts uses would be the constant of a.ts.
  assert.match(text, /const aLimit = 3;\nconst aURL = "http:\/\/localhost";/);
  assert.match(text, /await vu\.get\(aURL, \{ query: \{ limit: String\(aLimit\) \} \}\);/);
  assert.match(text, /const limit = 1;\n {4}const target = new URL\("\/b", "http:\/\/localhost"\);\n {4}await vu\.get\(target\.href, \{ query: \{ limit: String\(limit \+ aLimit\) \} \}\);/);
  assert.match(text, /flows: \[\{ flow: a, loops: 1 \}, \{ flow: b, loops: 1 \}\]/);
  assert.deepEqual(outlineOf(text).flows, ["A", "B"]);
});

test("flows of the configuration itself, and a profile that is not written as data", () => {
  const read = singleFileProject({
    "": `import { defineProject, flow } from 'breaktest';
import { staging } from './profiles';

const greeting = "hello";
export const one = flow({ name: "One" }, async (vu) => { vu.log(greeting); });
const two = flow({ name: "Two" }, async (vu) => { await vu.get("/two"); });

export default defineProject({
    name: "Inline",
    profiles: { local: { http: { baseUrl: "http://localhost" } }, staging },
    tests: { both: { duration: "1m", flows: [{ flow: one, loops: 1 }, { flow: two, loops: 1 }] } }
});
`,
    "profiles.ts": `export const staging = { http: { baseUrl: "https://staging.example" } };
`,
  }, "plan.ts");
  assert.deepEqual(read.flows.map((f) => f.id), ["#one", "#two"]);
  assert.deepEqual(read.profiles, [{ name: "local", isDefault: false }, { name: "staging", isDefault: false }]);
  assert.equal(read.defaultProfile, "local");
  const local = read.build({ flows: ["#two"], profile: "local", tests: ["both"] }).text;
  assert.match(local, /^import \{ defineProject, flow \} from 'breaktest';\n\nexport const two = flow\(/);
  assert.ok(!local.includes("greeting") && !local.includes("staging"));
  assert.match(local, /profiles: \{ local: \{ default: true, http: \{ baseUrl: "http:\/\/localhost" \} \} \},/);
  assert.match(local, /tests: \{ both: \{ duration: "1m", flows: \[\{ flow: two, loops: 1 \}\] \} \}\n\}\);\n$/);
  // A shorthand profile is marked the default around what it is.
  const staging = read.build({ flows: ["#one", "#two"], profile: "staging", tests: [] }).text;
  assert.match(staging, /const staging = \{ http: \{ baseUrl: "https:\/\/staging\.example" \} \};/);
  assert.ok(!staging.includes("local:"));
  assert.deepEqual(outlineOf(staging).flows, ["One", "Two"]);
});

test("a configuration that cannot be read as data, and code one file cannot hold, are refused with the reason", () => {
  assert.throws(() => singleFileProject({ "": `export const nothing = 1;\n` }, CONFIG), /has no `defineProject\(\{ … \}\)` to export from/);
  assert.throws(() => singleFileProject({ "": `import { defineProject } from "breaktest";\nconst settings = { tests: {} };\nexport default defineProject(settings);\n` }, CONFIG), /is computed/);
  assert.throws(() => singleFileProject({ "": `import { defineProject } from "breaktest";\nconst tests = {};\nexport default defineProject({ tests });\n` }, CONFIG), /The tests of breaktest\.config\.ts are computed/);
  assert.throws(() => singleFileProject({ "": `import { defineProject } from "breaktest";\nimport main from "./flows/main";\nexport default defineProject({ tests: {} });\n` }, CONFIG), /breaktest\.config\.ts:2: cannot find `\.\/flows\/main`/);
  const whole = singleFileProject({
    "": `import { defineProject } from "breaktest";\nimport main from "./main";\nexport default defineProject({ tests: {} });\n`,
    "main.ts": `import { flow } from "breaktest";\nimport * as helpers from "./helpers";\nexport default flow({ name: "Main" }, async (vu) => { vu.log(Object.keys(helpers).join()); });\n`,
    "helpers.ts": `export const a = 1;\n`,
  }, CONFIG);
  assert.throws(() => whole.build({ flows: ["main.ts#default"], profile: null, tests: [] }), /main\.ts:3: the whole module `helpers` is used as a value/);
});

test("the file is proposed under the flow's name, or the project's for several", () => {
  const read = singleFileProject(project, CONFIG);
  assert.equal(suggestedFileName(read, [SEARCH]), "search.ts");
  assert.equal(suggestedFileName(read, [SEARCH, LOGIN]), "tricky.ts");
  assert.equal(suggestedFileName({ name: null, flows: [] }, []), "flows.ts");
});
