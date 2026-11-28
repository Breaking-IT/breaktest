// The Playwright types of browser flows (packages/breaktest/playwright.d.ts) checked by the
// compiler over a realistic flow: in the editor's own service (ES2022, no DOM), and as `tsc`
// checks a project that `bt init-types` set up (no `lib`, so with the DOM) and one without the
// DOM, both with the declaration files themselves checked too.
import { test } from "node:test";
import assert from "node:assert/strict";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import ts from "typescript";
import { createTsService, virtualName } from "../src/lib/ts-service.ts";
import { diskDeclarations } from "./support/declarations.ts";

const INDEX = fileURLToPath(new URL("../../../packages/breaktest/index.d.ts", import.meta.url));

const FLOW = `import { flow } from "breaktest";
import type { Playwright } from "breaktest";

async function signIn(page: Playwright.Page, user: string): Promise<void> {
    await page.getByLabel("User name").fill(user);
    await page.getByLabel("Password").fill("secret");
    await page.getByRole("button", { name: "Sign in" }).click();
    await page.waitForURL(/\\/account/);
    await page.waitForURL(url => url.pathname.startsWith("/account"));
}

export const shop = flow({ name: "Shop" }, async vu => {
    const page = await vu.page();
    const statuses: number[] = [];
    page.on("response", response => { statuses.push(response.status()); });
    await vu.transaction("Home", async () => {
        const response = await page.goto("/");
        if (!response || !response.ok()) throw new Error(\`home: \${response?.status()}\`);
    });
    await signIn(page, "alice");
    const rows: number = await page.locator("table.orders tr").count();
    if (rows < 1) throw new Error("no orders");
    const title: string = await page.title();
    if (!title.includes("Shop")) throw new Error(title);
    await page.locator("input[type=file]").setInputFiles("data/avatar.png");
    await page.locator("#doc").setInputFiles({ name: "note.txt", mimeType: "text/plain", buffer: new Uint8Array([104, 105]) });
    await page.setInputFiles("#more", [{ name: "a.csv", buffer: new Uint8Array([1, 2]).buffer }]);
    const shot = await page.screenshot({ fullPage: true });
    const encoded: string = shot.toString("base64");
    const context = await vu.browserContext();
    const cookies = await context.cookies();
    if (!cookies.some(c => c.name === "session")) throw new Error("no session cookie " + encoded.length);
    const heading = await page.locator("h1").evaluate(el => el.textContent ?? "");
    const count = await page.evaluate("document.querySelectorAll('li').length");
    const browser = await vu.browser();
    const version: string = browser.version();
    try {
        await page.getByText("Done").waitFor({ timeout: 1000 });
    } catch (e) {
        if ((e as Playwright.errors.TimeoutError).name !== "TimeoutError") throw e;
    }
    page.once("dialog", dialog => dialog.accept());
    const [download] = await Promise.all([page.waitForEvent("download"), page.getByText("Export").click()]);
    await page.route("**/api/*", route => route.fulfill({ status: 200, json: { ok: true } }));
    log.info(\`\${heading} \${count} \${version} \${download.suggestedFilename()} \${statuses.length}\`);
    await vu.sleep("1s");
});
`;
/** A misspelt method: proves the page is typed, not `any`. */
const MISSPELT = `import { flow } from "breaktest";
export const bad = flow({ name: "Bad" }, async vu => {
    const page = await vu.page();
    await page.gotoo("/");
});
`;

/** The editor's service: ES2022 only, as the app runs it. */
function editorProblems(text: string) {
  const service = createTsService(diskDeclarations());
  service.setFile(virtualName("flow.ts"), text);
  return service.diagnostics(virtualName("flow.ts")).map((p) => p.message);
}

/** `tsc` over a project of one flow, the declaration files checked too (no skipLibCheck).
 *  `dom`: no `lib`, as the tsconfig.json of `bt init-types`; else ES2022 and a `console`. */
function compile(text: string, dom: boolean): string[] {
  const dir = mkdtempSync(join(tmpdir(), "bt-browser-types-"));
  try {
    const roots = [join(dir, "flow.ts")];
    writeFileSync(roots[0], text);
    if (!dom) {
      roots.push(join(dir, "console.d.ts"));
      writeFileSync(roots[1], "interface Console { info(...data: any[]): void; debug(...data: any[]): void; warn(...data: any[]): void; error(...data: any[]): void }\n");
    }
    const options: ts.CompilerOptions = {
      target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.ESNext, moduleResolution: ts.ModuleResolutionKind.Bundler,
      strict: true, noEmit: true, paths: { breaktest: [INDEX] },
      ...(dom ? {} : { lib: ["lib.es2022.d.ts"], types: [] }),
    };
    const program = ts.createProgram(roots, options);
    assert.ok(program.getSourceFiles().some((f) => f.fileName.endsWith("/packages/breaktest/playwright.d.ts")), "playwright.d.ts is loaded");
    assert.equal(program.getSourceFiles().some((f) => f.fileName.endsWith("/lib.dom.d.ts")), dom, "the DOM library is loaded only with dom");
    return ts.getPreEmitDiagnostics(program).map((d) => `${d.file ? d.file.fileName.slice(d.file.fileName.lastIndexOf("/") + 1) : ""}: ${ts.flattenDiagnosticMessageText(d.messageText, "\n")}`);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

test("a browser flow has no problems in the editor", () => {
  assert.deepEqual(editorProblems(FLOW), []);
});

test("a misspelt page method is a problem in the editor", () => {
  const problems = editorProblems(MISSPELT);
  assert.equal(problems.length, 1, problems.join("\n"));
  assert.match(problems[0], /Property 'gotoo' does not exist on type 'Page'/);
});

test("the editor completes the members of the page", () => {
  const text = MISSPELT.replace("page.gotoo(\"/\")", "page.");
  const service = createTsService(diskDeclarations());
  service.setFile(virtualName("flow.ts"), text);
  const at = text.indexOf("page.") + "page.".length;
  const names = (service.complete(virtualName("flow.ts"), at, true)?.entries ?? []).map((e) => e.name);
  for (const name of ["goto", "getByRole", "locator", "waitForURL", "screenshot"]) assert.ok(names.includes(name), `${name} offered`);
});

for (const dom of [false, true]) {
  const mode = dom ? "with the DOM library" : "with ES2022 only";
  test(`tsc checks a browser flow and the declarations ${mode} without errors`, () => {
    assert.deepEqual(compile(FLOW, dom), []);
  });
  test(`tsc finds a misspelt page method ${mode}`, () => {
    const problems = compile(MISSPELT, dom);
    assert.equal(problems.length, 1, problems.join("\n"));
    assert.match(problems[0], /^flow\.ts: Property 'gotoo' does not exist on type 'Page'/);
  });
}
