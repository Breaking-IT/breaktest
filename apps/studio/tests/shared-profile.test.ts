import { test } from "node:test";
import assert from "node:assert/strict";
import { typescriptOutline, projectVariables } from "../src/lib/typescript-plan.ts";
import { formModel, applyForm, shareProfiles, unshareProfiles, profileCsvFiles } from "../src/lib/typescript-forms.ts";
import { withShared, inheritedSettings } from "../src/lib/profile-edit.ts";

const config = `import { defineProject, env } from "breaktest";
export default defineProject({
    name: "shop",
    profiles: {
        acc: {
            default: true,
            http: { baseUrl: env("BASE", "https://acc.example"), followRedirects: false },
            headers: { "x-env": "acc" },
            variables: { campaignId: "spring-sale", clientId: "abc", env: "acc" },
            files: [{ file: "data/users.csv", order: "random" }],
        },
        "checkout": {
            http: { baseUrl: env("BASE", "https://acc.example"), followRedirects: false },
            headers: { "x-env": "acc" },
            variables: { campaignId: "summer-sale", clientId: "abc", env: "acc" },
            files: [{ file: "data/users.csv", order: "random" }],
        },
        partners: {
            http: { baseUrl: env("BASE", "https://acc.example"), followRedirects: false },
            headers: { "x-env": "acc" },
            variables: { campaignId: "spring-sale", clientId: "abc", env: "acc", weight: "40" },
            files: [{ file: "data/partners.csv" }],
        },
    },
    tests: {},
});
`;
const node = (text: string, kind: string, label?: string) => typescriptOutline(text, "breaktest.config.ts").outline.find((n) => n.kind === kind && (label === undefined || n.label === label))!;

test("a profile takes the shared settings and wins with its own", () => {
  const shared = { http: { baseUrl: "https://acc", responseTimeout: "30s" }, headers: { Accept: "*/*", "X-Env": "acc" }, variables: { a: "1", b: "2" }, files: ["data/users.csv"], cookies: false };
  assert.deepEqual(withShared(shared, { default: true, http: { baseUrl: "https://prod" }, headers: { accept: "text/html" }, variables: { b: "3" }, files: [] }), {
    http: { baseUrl: "https://prod", responseTimeout: "30s" }, headers: { "X-Env": "acc", accept: "text/html" }, variables: { a: "1", b: "3" }, files: [], cookies: false, default: true,
  });
  assert.deepEqual(inheritedSettings(shared, { variables: { b: "3" } }, "variables"), [{ name: "a", value: "1", overridden: false }, { name: "b", value: "2", overridden: true }]);
  assert.deepEqual(inheritedSettings(shared, { headers: { "x-env": "prod" } }, "headers").map((r) => r.overridden), [false, true]);
  assert.deepEqual(inheritedSettings(undefined, {}, "variables"), []);
});

test("creating the shared profile moves what every profile sets alike", () => {
  const shared = shareProfiles(config, config);
  // The engine's view is the same: each profile with the shared profile under it.
  const before = formModel(config, node(config, "profile", "acc"), { config })!.plan as any;
  const after = formModel(shared, node(shared, "profile", "acc"), { config: shared })!.plan as any;
  assert.deepEqual(after, before);
  const model = formModel(shared, node(shared, "sharedProfile"), { config: shared })!;
  assert.equal(model.kind, "sharedProfile");
  assert.deepEqual(model.path, ["sharedProfile"]);
  assert.deepEqual(model.data, { sharedProfile: {
    http: { baseUrl: '${env("BASE", "https://acc.example")}', followRedirects: false },
    headers: { "x-env": "acc" },
    variables: { clientId: "abc", env: "acc" },
  } });
  // What differs stays in the profiles; a profile with nothing left of a section loses it.
  assert.deepEqual(formModel(shared, node(shared, "profile", "checkout"), { config: shared })!.data, { profiles: { "checkout": { variables: { campaignId: "summer-sale" }, files: [{ file: "data/users.csv", order: "random" }] } } });
  assert.match(shared, /sharedProfile: \{\n        http: \{ baseUrl: env\("BASE", "https:\/\/acc.example"\), followRedirects: false \},\n        headers: \{ "x-env": "acc" \},/);
  assert.throws(() => shareProfiles(shared, shared), /already/);
  // Deleting it writes its settings back into every profile.
  const back = unshareProfiles(shared, shared);
  assert.ok(!back.includes("sharedProfile"));
  assert.deepEqual(formModel(back, node(back, "profile", "acc"), { config: back })!.plan, before);
});

test("the shared profile is in the explorer and its form edits it", () => {
  const text = shareProfiles(config, config);
  const outline = typescriptOutline(text, "breaktest.config.ts").outline.filter((n) => n.section === "profiles");
  assert.deepEqual(outline.map((n) => [n.kind, n.label]), [["sharedProfile", "Shared profile"], ["profile", "acc"], ["profile", "checkout"], ["profile", "partners"]]);
  const shared = node(text, "sharedProfile"), model = formModel(text, shared, { config: text })!;
  const data = structuredClone(model.data) as any;
  data.sharedProfile.variables.env = "acc2";
  const edited = applyForm(text, text, shared, data, { config: text });
  assert.match(edited, /variables: \{ clientId: "abc", env: "acc2" \}/);
  // A profile's form knows the shared settings it starts from.
  const profile = formModel(edited, node(edited, "profile", "partners"), { config: edited })!;
  assert.deepEqual((profile.shared as any).variables, { clientId: "abc", env: "acc2" });
  assert.deepEqual((profile.data as any).profiles.partners.variables, { campaignId: "spring-sale", weight: "40" });
});

test("variables and test data come from the shared profile too", () => {
  const text = `import { defineProject } from "breaktest";
export default defineProject({
    sharedProfile: { variables: { thinkMin: "5s", thinkMax: "25s" }, files: ["data/users.csv"] },
    profiles: { acc: { default: true }, slow: { variables: { thinkMax: "60s" }, files: ["data/slow.csv"] } },
    tests: {},
});
`;
  assert.deepEqual(projectVariables(text, "breaktest.config.ts"), { thinkMin: "5s", thinkMax: "25s" });
  assert.deepEqual(projectVariables(text, "breaktest.config.ts", "slow"), { thinkMin: "5s", thinkMax: "60s" });
  assert.deepEqual(profileCsvFiles(text).map((f) => f.file), ["data/users.csv", "data/slow.csv"]);
});

test("profiles written as code are not shared", () => {
  const text = `import { defineProject } from "breaktest";
const base = { http: { baseUrl: "https://acc" } };
export default defineProject({ profiles: { acc: { ...base, default: true }, b: base }, tests: {} });
`;
  assert.throws(() => shareProfiles(text, text), /Profile acc is partly code/);
  const none = `import { defineProject } from "breaktest";\nexport default defineProject({ tests: {} });\n`;
  assert.throws(() => shareProfiles(none, none), /add a profile first/);
});
