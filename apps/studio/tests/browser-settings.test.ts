import { test } from "node:test";
import assert from "node:assert/strict";
import { typescriptOutline } from "../src/lib/typescript-plan.ts";
import { formModel, applyForm } from "../src/lib/typescript-forms.ts";
import {
  DEFAULT_METRICS, HEADLESS_IDENTITIES, NETWORK_PRESETS, networkChoice, networkDrafts, networkProblem, networkValue, NEW_USER_CONTEXTS, PAGE_METRICS, VIEWPORT_PRESETS, codeSource, defaultText, durationProblem, editList, editSetting, editSettings, effective, isCode, lookup,
  metricsChosen, metricsValue, missingMobile, numberProblem, parseViewport, presetOf, qualityProblem, sizeProblem, valueText,
} from "../src/lib/browser-settings.ts";

// The browser settings as the profile and flow forms edit them: an edit of the form model
// (browser-settings.ts), written into the source (typescript-forms.ts), read back.
const all = (nodes: any[]): any[] => nodes.flatMap((n) => [n, ...all(n.children)]);
const pick = (text: string, kind: string, label: string) => all(typescriptOutline(text).outline).find((n) => n.kind === kind && n.label === label);
const model = (text: string, kind: string, label: string) => formModel(text, pick(text, kind, label))!;
/** The form model of an item edited by `change`, written back into `text`. */
function write(text: string, kind: string, label: string, change: (data: any, path: string[]) => any): string {
  const node = pick(text, kind, label), read = model(text, kind, label);
  const result = applyForm(text, text, node, change(read.data, read.path), {});
  assert.equal(typescriptOutline(result).diagnostics.length, 0, result);
  return result;
}
/** The browser settings of a profile or a flow's override, as the form reads them. */
const browserOf = (text: string, kind: string, label: string) => {
  const read = model(text, kind, label), item = (read.data as any)[read.path[0]][read.path[1]];
  return kind === "profile" ? item.browser : item.overrides?.browser;
};
const profileBase = (path: string[]) => [...path, "browser"];

const config = `import { defineProject } from "breaktest";
import { shop } from "./flows/shop";

export default defineProject({
    profiles: {
        // the shop under test
        local: {
            default: true,
            http: { baseUrl: "http://localhost:8080" }, // local server
        },
    },
    tests: { load: { duration: "1m", flows: [{ flow: shop, loops: 1 }] } },
});
`;

test("a resolution preset writes the first browser key of a profile, and clearing it takes the object out", () => {
  const phone = VIEWPORT_PRESETS.find((p) => p.kind === "phone")!;
  const set = write(config, "profile", "local", (data, path) => editSetting(data, profileBase(path), ["viewport"], { width: phone.width, height: phone.height }));
  assert.equal(set, config.replace(`http: { baseUrl: "http://localhost:8080" }, // local server\n`, `http: { baseUrl: "http://localhost:8080" }, // local server\n            browser: { viewport: { width: 390, height: 844 } },\n`));
  assert.deepEqual(browserOf(set, "profile", "local"), { viewport: { width: 390, height: 844 } });
  assert.equal(presetOf(browserOf(set, "profile", "local").viewport), phone);
  // A custom size replaces it in place; clearing the last setting removes `browser`.
  const custom = write(set, "profile", "local", (data, path) => editSetting(data, profileBase(path), ["viewport"], { width: 1600, height: 1000 }));
  assert.equal(custom, set.replace("{ width: 390, height: 844 }", "{ width: 1600, height: 1000 }"));
  assert.equal(presetOf(browserOf(custom, "profile", "local").viewport), undefined);
  const cleared = write(custom, "profile", "local", (data, path) => editSetting(data, profileBase(path), ["viewport"], undefined));
  assert.equal(cleared, config);
});

test("each kind of control writes what one would type and reads back the same", () => {
  const edits: [string[], unknown, string][] = [
    [["timeout"], "15s", 'timeout: "15s"'],
    [["navigationTimeout"], "1m", 'navigationTimeout: "1m"'],
    [["capture"], false, "capture: false"],
    [["actionTimings"], true, "actionTimings: true"],
    [["metrics"], metricsValue([...PAGE_METRICS]), 'metrics: ["FCP", "LCP", "CLS", "INP", "DOMContentLoaded", "Load"]'],
    [["screenshots", "type"], "jpeg", 'screenshots: { type: "jpeg" }'],
    [["context", "locale"], "nl-NL", 'context: { locale: "nl-NL" }'],
    [["context", "geolocation"], { latitude: 52.37, longitude: 4.9 }, "context: { geolocation: { latitude: 52.37, longitude: 4.9 } }"],
    [["context", "permissions"], ["geolocation"], 'context: { permissions: ["geolocation"] }'],
    [["context", "httpCredentials"], { username: "tester", password: "" }, 'context: { httpCredentials: { username: "tester", password: "" } }'],
    [["context", "extraHTTPHeaders"], { "x-load": "1" }, 'context: { extraHTTPHeaders: { "x-load": "1" } }'],
    [["context", "deviceScaleFactor"], 2, "context: { deviceScaleFactor: 2 }"],
    [["context", "serviceWorkers"], "block", 'context: { serviceWorkers: "block" }'],
    [["context", "baseURL"], "http://localhost:3000/app/", 'context: { baseURL: "http://localhost:3000/app/" }'],
    [["block"], ["*.doubleclick.net"], 'block: ["*.doubleclick.net"]'],
    [["headlessIdentity"], "headless", 'headlessIdentity: "headless"'],
    [["newUserContext"], "reset", 'newUserContext: "reset"'],
  ];
  for (const [path, value, written] of edits) {
    const text = write(config, "profile", "local", (data, p) => editSetting(data, profileBase(p), path, value));
    assert.ok(text.includes(`browser: { ${written} }`), `${path.join(".")}:\n${text}`);
    assert.deepEqual(lookup(browserOf(text, "profile", "local"), path).value, value, path.join("."));
    assert.equal(write(text, "profile", "local", (data, p) => editSetting(data, profileBase(p), path, undefined)), config, path.join("."));
  }
  // Two settings of `context`, then one cleared: the other stays, in its object.
  const two = write(config, "profile", "local", (data, p) => editSettings(data, profileBase(p), [[["context", "isMobile"], true], [["context", "hasTouch"], true]]));
  assert.ok(two.includes("browser: { context: { isMobile: true, hasTouch: true } }"), two);
  const one = write(two, "profile", "local", (data, p) => editSetting(data, profileBase(p), ["context", "isMobile"], undefined));
  assert.ok(one.includes("browser: { context: { hasTouch: true } }"), one);
});

const written = `import { defineProject, env } from "breaktest";
const ads = ["*.doubleclick.net"];
const mobile = { isMobile: true };

export default defineProject({
    profiles: {
        local: {
            default: true,
            http: { baseUrl: "http://localhost:8080" },
            browser: {
                // The lab sets its own limit.
                timeout: env("BROWSER_TIMEOUT", "15s"),
                block: [...ads, "google-analytics.com"],
                context: { locale: "en-GB", userAgent: \`bt \${env("RUN", "1")}\` },
                screenshots: { type: "jpeg", quality: 80 },
            },
        },
        lab: { browser: { ...mobile, timeout: "5s" } },
        named: { browser: mobile },
    },
});
`;

test("values written in code are shown as code, never edited, and stay byte for byte", () => {
  const browser = browserOf(written, "profile", "local");
  assert.ok(isCode(browser.timeout));
  assert.equal(codeSource(browser.timeout), 'env("BROWSER_TIMEOUT", "15s")');
  assert.ok(isCode(browser.block));
  assert.equal(codeSource(browser.block), '[...ads, "google-analytics.com"]');
  assert.equal(codeSource(browser.context.userAgent), '`bt ${env("RUN", "1")}`');
  assert.equal(lookup(browser, ["block", 0]).code, browser.block, "an item of a computed list is that code");
  // Editing around them: only the member that changed.
  const edited = write(written, "profile", "local", (data, p) => editSetting(data, profileBase(p), ["context", "locale"], "nl-NL"));
  assert.equal(edited, written.replace('locale: "en-GB"', 'locale: "nl-NL"'));
  const added = write(written, "profile", "local", (data, p) => editSetting(data, profileBase(p), ["viewport"], { width: 1280, height: 720 }));
  assert.equal(added, written.replace('                screenshots: { type: "jpeg", quality: 80 },\n', '                screenshots: { type: "jpeg", quality: 80 },\n                viewport: { width: 1280, height: 720 },\n'));
  const lessQuality = write(written, "profile", "local", (data, p) => editSetting(data, profileBase(p), ["screenshots", "quality"], undefined));
  assert.equal(lessQuality, written.replace("{ type: \"jpeg\", quality: 80 }", "{ type: \"jpeg\" }"));
  // A control on a code value refuses, with or without a value.
  const read = model(written, "profile", "local");
  for (const path of [["timeout"], ["block"], ["block", 0]]) {
    assert.throws(() => editSetting(read.data, profileBase(read.path), path, "1s"), /written as code/);
    assert.throws(() => editSetting(read.data, profileBase(read.path), path, undefined), /written as code/);
  }
  assert.throws(() => editList(read.data, profileBase(read.path), ["block"], { type: "add", value: "x.com" }), /written as code/);
  // A preset's mobile settings land in the order they are offered, after what is there.
  const mobile = write(written, "profile", "local", (data, p) => editSettings(data, profileBase(p), [[["context", "isMobile"], true], [["context", "hasTouch"], true], [["context", "deviceScaleFactor"], 3]]));
  assert.ok(mobile.includes('context: { locale: "en-GB", userAgent: `bt ${env("RUN", "1")}`, isMobile: true, hasTouch: true, deviceScaleFactor: 3 },'), mobile);
  // A form left alone writes nothing.
  assert.equal(applyForm(written, written, pick(written, "profile", "local"), read.data), written);
});

test("browser settings written whole as code are code, and the rest of the profile edits around them", () => {
  for (const [label, source] of [["lab", "{ ...mobile, timeout: \"5s\" }"], ["named", "mobile"]]) {
    const browser = browserOf(written, "profile", label);
    assert.ok(isCode(browser), label);
    assert.equal(codeSource(browser), source);
    const read = model(written, "profile", label);
    assert.throws(() => editSetting(read.data, profileBase(read.path), ["viewport"], { width: 1, height: 1 }), /written as code/);
    const edited = write(written, "profile", label, (data, p) => editSetting(data, p, ["default"], true));
    assert.ok(edited.includes(`${label}: { browser: ${source}, default: true }`), edited);
  }
});

test("a setting the form cannot read at all is left to the code and never written over", () => {
  const text = written.replace("named: { browser: mobile },", "named: { variables: { ...shared }, browser: mobile },");
  const read = model(text, "profile", "named");
  assert.deepEqual(read.computed, { variables: "{ ...shared }" });
  const node = pick(text, "profile", "named"), data = structuredClone(read.data) as any;
  data.profiles.named.variables = { user: "x" };
  assert.throws(() => applyForm(text, text, node, data), /`variables` is computed in the code/);
});

const flowText = `import { flow } from "breaktest";

export const shop = flow({
    name: "Shop",
    // mobile layout
    overrides: { http: { responseTimeout: "5s" } },
}, async (vu) => {
    const page = await vu.page();
    await page.goto("/");
});
`;
const flowBase = (path: string[]) => [...path, "overrides", "browser"];
const flowRoot = (path: string[]) => [...path, "overrides"];

test("a flow override is made, and taken out with the objects it leaves empty", () => {
  const set = write(flowText, "flow", "Shop", (data, p) => editSetting(data, flowBase(p), ["viewport"], { width: 390, height: 844 }, flowRoot(p)));
  assert.equal(set, flowText.replace('overrides: { http: { responseTimeout: "5s" } }', 'overrides: { http: { responseTimeout: "5s" }, browser: { viewport: { width: 390, height: 844 } } }'));
  assert.deepEqual(browserOf(set, "flow", "Shop"), { viewport: { width: 390, height: 844 } });
  // "Use the profile's value": the override goes, the HTTP override stays.
  const back = write(set, "flow", "Shop", (data, p) => editSetting(data, flowBase(p), ["viewport"], undefined, flowRoot(p)));
  assert.equal(back, flowText);
  // Without other overrides, `overrides` itself goes too.
  const bare = flowText.replace('    // mobile layout\n    overrides: { http: { responseTimeout: "5s" } },\n', "");
  const made = write(bare, "flow", "Shop", (data, p) => editSetting(data, flowBase(p), ["context", "isMobile"], true, flowRoot(p)));
  assert.ok(made.includes('flow({\n    name: "Shop",\n    overrides: { browser: { context: { isMobile: true } } },\n}'), made);
  assert.equal(write(made, "flow", "Shop", (data, p) => editSetting(data, flowBase(p), ["context", "isMobile"], undefined, flowRoot(p))), bare);
  // The flow's `browser` option: written, and taken out again.
  const marked = write(bare, "flow", "Shop", (data, p) => { data[p[0]][p[1]].browser = true; return data; });
  assert.ok(marked.includes('name: "Shop",\n    browser: true,'), marked);
  assert.equal(write(marked, "flow", "Shop", (data, p) => { delete data[p[0]][p[1]].browser; return data; }), bare);
});

test("an override written in code in a flow is code, and the flow's other overrides edit around it", () => {
  const text = flowText.replace('overrides: { http: { responseTimeout: "5s" } }', 'overrides: { http: { responseTimeout: "5s" }, browser: { block: [...ads], viewport: size } }');
  const browser = browserOf(text, "flow", "Shop");
  assert.ok(isCode(browser.block) && isCode(browser.viewport));
  const edited = write(text, "flow", "Shop", (data, p) => editSetting(data, flowBase(p), ["timeout"], "2s", flowRoot(p)));
  assert.equal(edited, text.replace("viewport: size }", 'viewport: size, timeout: "2s" }'));
});

test("where a flow's value comes from: its override, the profile, or the default", () => {
  const profile = { viewport: { width: 1440, height: 900 }, block: ["a.com"], context: { locale: "en-GB", permissions: ["geolocation"], extraHTTPHeaders: { x: "1" } }, screenshots: { type: "jpeg" }, timeout: "${env(\"T\")}" };
  assert.deepEqual(effective(profile, undefined, ["viewport"]), { origin: "profile", value: { width: 1440, height: 900 } });
  assert.deepEqual(effective(profile, { viewport: { width: 390, height: 844 } }, ["viewport"]), { origin: "flow", value: { width: 390, height: 844 } });
  assert.deepEqual(effective(profile, {}, ["navigationTimeout"]), { origin: "default" });
  // `context` and `screenshots` merge per field.
  assert.deepEqual(effective(profile, { context: { isMobile: true } }, ["context", "locale"]), { origin: "profile", value: "en-GB" });
  assert.deepEqual(effective(profile, { screenshots: { onError: false } }, ["screenshots", "type"]), { origin: "profile", value: "jpeg" });
  // A list replaces whole; an empty `block` blocks nothing, an empty `permissions` or header map is the profile's.
  assert.deepEqual(effective(profile, { block: ["b.com"] }, ["block"]), { origin: "flow", value: ["b.com"] });
  assert.deepEqual(effective(profile, { block: [] }, ["block"]), { origin: "flow", value: [] });
  assert.deepEqual(effective(profile, { context: { permissions: [] } }, ["context", "permissions"]), { origin: "profile", value: ["geolocation"] });
  assert.deepEqual(effective(profile, { context: { extraHTTPHeaders: {} } }, ["context", "extraHTTPHeaders"]), { origin: "profile", value: { x: "1" } });
  // A profile value in code is code: what it is, the code says.
  assert.equal(effective(profile, {}, ["timeout"]).code, '${env("T")}');
  assert.equal(effective("${mobile}", {}, ["context", "isMobile"]).code, "${mobile}");
  assert.equal(valueText(["timeout"], profile.timeout), 'set in code: env("T")');
  assert.equal(valueText(["viewport"], profile.viewport), "1440 × 900");
  // The defaults shown when nothing sets it.
  assert.match(defaultText(["viewport"]), /1280 × 720/);
  // The headless identity's choices come from the schema; regular Chrome is the default.
  assert.deepEqual(HEADLESS_IDENTITIES, ["chrome", "headless"]);
  assert.equal(defaultText(["headlessIdentity"]), "chrome");
  // A new user takes over a reset context unless told otherwise.
  assert.deepEqual(NEW_USER_CONTEXTS, ["new", "reset"]);
  assert.equal(defaultText(["newUserContext"]), "new");
  assert.match(defaultText(["navigationTimeout"], { timeout: "10s" }), /10s, the action timeout/);
  assert.match(defaultText(["context", "baseURL"], { baseUrl: "http://localhost:8080" }), /http:\/\/localhost:8080, the profile's HTTP base URL/);
  assert.match(defaultText(["context", "baseURL"], { baseUrl: "${env(\"URL\")}" }), /no fixed HTTP base URL/);
});

test("a flow's list replaces the profile's whole, and starts from it or from nothing", () => {
  const base = ["flows", "shop", "overrides", "browser"], root = ["flows", "shop", "overrides"];
  const empty: any = { flows: { shop: { name: "Shop" } } };
  // Start from the profile's list: a copy, which then is the flow's own.
  const started: any = editSetting(empty, base, ["block"], ["a.com", "b.com"], root);
  const moved: any = editList(started, base, ["block"], { type: "move", index: 1, by: -1 }, root, true);
  assert.deepEqual(moved.flows.shop.overrides.browser.block, ["b.com", "a.com"]);
  const changed: any = editList(moved, base, ["block"], { type: "set", index: 0, value: "c.com" }, root, true);
  assert.deepEqual(changed.flows.shop.overrides.browser.block, ["c.com", "a.com"]);
  // A flow that removes its last pattern blocks nothing: `block: []`, not the profile's list.
  let flow: any = editList(changed, base, ["block"], { type: "remove", index: 0 }, root, true);
  flow = editList(flow, base, ["block"], { type: "remove", index: 0 }, root, true);
  assert.deepEqual(flow.flows.shop.overrides.browser.block, []);
  // "Use the profile's value" takes it out, and the emptied overrides with it.
  assert.deepEqual(editSetting(flow, base, ["block"], undefined, root), empty);
  // A profile's list goes with its last pattern.
  const profile: any = { profiles: { local: { browser: { block: ["a.com"] } } } };
  assert.deepEqual(editList(profile, ["profiles", "local", "browser"], ["block"], { type: "remove", index: 0 }), { profiles: { local: {} } });
  const added: any = editList({ profiles: { local: {} } }, ["profiles", "local", "browser"], ["ignore"], { type: "add", value: "cdn.example.com/${x}" });
  assert.deepEqual(added.profiles.local.browser.ignore, ["cdn.example.com/$${x}"], "a `${` typed is text, not code");
  assert.throws(() => editList(profile, ["profiles", "local", "browser"], ["block"], { type: "set", index: 3, value: "x" }), /changed/);
});

test("page metrics: the default set is true, none is false, else the list in results order", () => {
  assert.deepEqual(PAGE_METRICS, ["FCP", "LCP", "CLS", "INP", "DOMContentLoaded", "Load"]);
  assert.deepEqual(DEFAULT_METRICS, ["LCP", "Load"]);
  assert.equal(metricsValue(DEFAULT_METRICS), true);
  assert.equal(metricsValue([]), false);
  assert.deepEqual(metricsValue(["Load", "INP", "FCP"]), ["FCP", "INP", "Load"]);
  assert.deepEqual(metricsChosen(undefined), DEFAULT_METRICS);
  assert.deepEqual(metricsChosen(true), DEFAULT_METRICS);
  assert.deepEqual(metricsChosen(false), []);
  assert.deepEqual(metricsChosen(["INP"]), ["INP"]);
});

test("presets, the mobile settings a tablet or phone offers, and sizes as typed", () => {
  for (const id of ["1920x1080", "1440x900", "1366x768", "1280x720", "768x1024", "390x844"]) assert.ok(VIEWPORT_PRESETS.some((p) => p.id === id), id);
  const tablet = VIEWPORT_PRESETS.find((p) => p.kind === "tablet")!, desktop = VIEWPORT_PRESETS[0];
  assert.deepEqual(missingMobile(tablet, () => undefined), { isMobile: true, hasTouch: true, deviceScaleFactor: 2 });
  assert.deepEqual(missingMobile(tablet, (key) => key === "isMobile" ? true : undefined), { hasTouch: true, deviceScaleFactor: 2 });
  assert.deepEqual(missingMobile(desktop, () => undefined), {}, "a desktop offers nothing");
  assert.deepEqual(parseViewport("390x844"), { width: 390, height: 844 });
  assert.deepEqual(parseViewport("1366×768"), { width: 1366, height: 768 });
  for (const bad of ["", "390", "0x844", "390x", "390 x 844", "12.5x3"]) assert.equal(parseViewport(bad), null, bad);
  assert.equal(sizeProblem("390"), "");
  assert.match(sizeProblem("0"), /at least 1/);
  assert.match(sizeProblem("wide"), /whole number/);
});

test("fields are checked as bt check checks them before anything is written", () => {
  assert.equal(durationProblem("30s"), "");
  assert.equal(durationProblem("1m30s"), "");
  assert.match(durationProblem("0"), /longer than zero/);
  assert.match(durationProblem("30"), /duration/);
  assert.equal(qualityProblem("80", "jpeg"), "");
  assert.match(qualityProblem("0", "jpeg"), /1 to 100/);
  assert.equal(qualityProblem("80", "webp"), "");
  assert.match(qualityProblem("80", "png"), /PNG has none/);
  assert.equal(numberProblem("2", { min: 0, above: true }), "");
  assert.match(numberProblem("0", { min: 0, above: true }), /Above 0/);
  assert.match(numberProblem("91", { min: -90, max: 90 }), /From -90 to 90/);
});

test("network throttling: presets, the custom fields as typed, and what is written", () => {
  assert.deepEqual(NETWORK_PRESETS.map((p) => [p.id, p.latencyMs, p.downloadKbps, p.uploadKbps]), [["3g", 2000, 400, 400], ["slow4g", 562.5, 1440, 675], ["fast4g", 165, 8100, 1350]]);
  assert.equal(defaultText(["network"]), "No throttling");
  assert.deepEqual([undefined, "none", "3g", "fast4g", { latency: "150ms" }].map(networkChoice), ["", "none", "3g", "fast4g", "custom"]);
  assert.deepEqual(networkDrafts("slow4g"), { latency: "562.5", down: "1440", up: "675" });
  assert.deepEqual(networkDrafts({ latency: "1s", downloadKbps: 500 }), { latency: "1000", down: "500", up: "" });
  assert.deepEqual(networkValue({ latency: "150", down: "", up: "" }), { latency: "150ms" });
  assert.deepEqual(networkValue({ latency: "562.5", down: "1440", up: "675" }), { latency: "562.5ms", downloadKbps: 1440, uploadKbps: 675 });
  assert.equal(networkValue({ latency: " ", down: "", up: "" }), undefined);
  assert.equal(networkProblem({ latency: "150", down: "", up: "" }), "");
  assert.match(networkProblem({ latency: "-1", down: "", up: "" }), /^Latency/);
  assert.match(networkProblem({ latency: "", down: "0", up: "" }), /^Download: Above 0/);
  assert.match(networkProblem({ latency: "", down: "", up: "fast" }), /^Upload/);
  assert.equal(valueText(["network"], "slow4g"), "Slow 4G");
  assert.equal(valueText(["network"], "none"), "None");
  assert.equal(valueText(["network"], { latency: "150ms", downloadKbps: 1000 }), "Custom: 150 ms latency, 1000 kbit/s down");
  // A flow's value replaces the profile's whole, and "none" turns a profile's throttle off.
  const profile = { network: "3g" };
  assert.deepEqual(effective(profile, undefined, ["network"]), { origin: "profile", value: "3g" });
  assert.deepEqual(effective(profile, { network: "none" }, ["network"]), { origin: "flow", value: "none" });
  assert.deepEqual(effective(profile, { network: { downloadKbps: 900 } }, ["network"]), { origin: "flow", value: { downloadKbps: 900 } });
  let data: any = editSetting({ profiles: { dev: {} } } as any, ["profiles", "dev", "browser"], ["network"], "3g");
  assert.deepEqual(data.profiles.dev.browser, { network: "3g" });
  data = editSetting(data, ["profiles", "dev", "browser"], ["network"], undefined);
  assert.deepEqual(data.profiles.dev, {}, "clearing takes the browser object out");
});
