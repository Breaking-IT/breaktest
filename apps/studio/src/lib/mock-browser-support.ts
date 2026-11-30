/** The browser preview's browser support, chosen with `?browserSupport=`: `missing` (nothing
 * installed), `headless` (only the headless shell), `installed`, or an install that fails:
 * `offline`, `no-node`, `no-space`. The preview's `shopBrowser` flow counts as a browser flow
 * (PREVIEW_BROWSER_USE), as the engine's check would say of one that calls `vu.page()`. */
import type { BrowserStatus, BrowserUse } from "./browser-support.ts";
import type { InstallEvent } from "./backend.ts";

export const BROWSER_SUPPORT = new URLSearchParams(globalThis.location?.search ?? "").get("browserSupport");
export const PREVIEW_BROWSER_USE: BrowserUse = { flows: ["flows/shop-browser.ts#shopBrowser"], tests: ["load"] };

const ROOT = "~/.bt/browser", SHELL = `${ROOT}/ms-playwright/chromium_headless_shell-1208`, CHROMIUM = `${ROOT}/ms-playwright/chromium-1208`;

export function mockBrowserSupport(scenario: string) {
  let shell = scenario === "headless" || scenario === "installed", chromium = scenario === "installed";
  let timer: ReturnType<typeof setTimeout> | undefined;
  let finish: ((event: InstallEvent) => void) | null = null;
  const noNode = "Node.js was not found on PATH: browser flows run Playwright on Node. Install Node, or set BT_NODE to its executable";
  const status = (): BrowserStatus => ({
    playwright: "1.58.2", ready: shell && scenario !== "no-node",
    missing: shell ? null : `Chromium's headless shell is not installed in ${ROOT}/ms-playwright or /Library/Application Support/BreakTest/browser/ms-playwright: run \`bt browser install\`, or \`sudo bt browser install --system\` for all users of this machine`,
    missingHeaded: chromium ? null : "--headed needs full Chromium, which is not installed: run `bt browser install` without --headless-only",
    root: ROOT, systemRoot: "/Library/Application Support/BreakTest/browser",
    package: { installed: true, version: "1.58.2", path: "/Applications/BreakTest Studio.app/Contents/Resources/runtime/playwright-core", source: "bundled" },
    node: scenario === "no-node" ? { error: noNode, required: ">=18" } : { path: "/Applications/BreakTest Studio.app/Contents/Resources/runtime/node/bin/node", version: "v24.11.1", source: "bundled", required: ">=18" },
    headless: { installed: shell, browserVersion: "145.0.7632.6", revision: "1208", path: SHELL, folder: shell ? "user" : null, sizeMb: 190 },
    chromium: { installed: chromium, browserVersion: "145.0.7632.6", revision: "1208", path: CHROMIUM, folder: chromium ? "user" : null, sizeMb: 330 },
  });
  return {
    browserStatus: async () => status(),
    browserInstall: async (headlessOnly: boolean, onEvent: (event: InstallEvent) => void) => {
      if (finish) throw new Error("browser support is already being installed");
      const script: InstallEvent[] = [];
      const line = (text: string) => script.push({ type: "line", line: text });
      if (scenario === "no-node") {
        script.push({ type: "done", ok: false, cancelled: false, error: noNode });
      } else {
        line(`Installing browser support into ${ROOT}:`);
        line("  playwright-core 1.58.2: bundled with bt, nothing to download");
        const wanted: ["Headless shell" | "Chromium", number][] = [];
        if (!shell) wanted.push(["Headless shell", 110]);
        else line("  Headless shell 145.0.7632.6: already there");
        if (!headlessOnly) { if (!chromium) wanted.push(["Chromium", 170]); else line("  Chromium 145.0.7632.6: already there"); }
        for (const [name, mib] of wanted) {
          line(`  ${name} 145.0.7632.6: downloading, about ${name === "Chromium" ? 330 : 190} MB on disk…`);
          line(`Downloading ${name === "Chromium" ? "Chrome for Testing" : "Chrome Headless Shell"} 145.0.7632.6 (playwright build v1208) from https://cdn.playwright.dev/…`);
          for (let p = 10; p <= 100; p += 10) {
            if (scenario === "offline" && p === 30) {
              line("Error: getaddrinfo ENOTFOUND cdn.playwright.dev");
              script.push({ type: "done", ok: false, cancelled: false, error: "Playwright's installer failed (exit status: 1); its output above says why. Run `bt browser install` again to resume" });
              break;
            }
            if (scenario === "no-space" && p === 60) {
              line("Error: ENOSPC: no space left on device, write");
              script.push({ type: "done", ok: false, cancelled: false, error: "Playwright's installer failed (exit status: 1); its output above says why. Run `bt browser install` again to resume" });
              break;
            }
            line(`|${"■".repeat(p / 5).padEnd(20)}| ${p}% of ${mib} MiB`);
          }
          if (script.at(-1)?.type === "done") break;
          line(`${name} 145.0.7632.6 (playwright build v1208) downloaded to ${name === "Chromium" ? CHROMIUM : SHELL}`);
        }
        if (script.at(-1)?.type !== "done") {
          line(`Installed Playwright 1.58.2 for browser flows in ${ROOT}`);
          script.push({ type: "done", ok: true, cancelled: false });
        }
      }
      finish = onEvent;
      const next = (at: number) => {
        const event = script[at];
        if (!event || !finish) return;
        if (event.type === "done") {
          // Installed before it is said, as the engine's status then reports it.
          if (event.ok) { shell = true; chromium ||= !headlessOnly; }
          const ended = finish;
          finish = null;
          ended(event);
          return;
        }
        finish(event);
        timer = setTimeout(() => next(at + 1), 180);
      };
      timer = setTimeout(() => next(0), 180);
    },
    browserInstallCancel: async () => {
      clearTimeout(timer);
      const ended = finish;
      finish = null;
      ended?.({ type: "done", ok: false, cancelled: true });
    },
  };
}
