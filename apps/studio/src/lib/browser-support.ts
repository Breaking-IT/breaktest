/** Browser support for browser flows: what `bt browser status` says is installed, whether
 * what is about to run needs it, and the install Studio runs for the user (`bt browser
 * install`, never `--system`: Studio does not ask for administrator rights). */

/** One browser as the engine reports it. */
export type BrowserState = { installed: boolean; browserVersion?: string | null; revision?: string | null; path?: string | null; folder?: string | null; sizeMb?: number | null };
/** `bt browser status --no-probe --format json`, as the desktop shell passes it on. */
export type BrowserStatus = {
  playwright: string;
  /** A headless run finds everything it needs (no browser was started to check). */
  ready: boolean;
  /** What a headless run lacks, and what a headed one lacks, as bt says it. */
  missing: string | null;
  missingHeaded: string | null;
  /** Where `bt browser install` installs for the user, and the machine-wide folder. */
  root: string;
  systemRoot: string | null;
  package: { installed: boolean; version?: string | null; path?: string | null; source?: string | null; ignored?: string | null };
  node: { path?: string | null; version?: string | null; source?: string | null; required?: string | null; error?: string | null };
  headless: BrowserState | null;
  chromium: BrowserState | null;
  /** Browser servers elsewhere that runs use (`BT_BROWSER_ENDPOINT` in the engine's
   * environment): how many, or why the value is not usable. Absent when not set. */
  endpoint?: { source?: string | null; count?: number | null; error?: string | null } | null;
};
/** Which flows drive a browser, and which tests run one of them (the engine's check: empty
 * lists when none does). The engine finds a browser flow from its code, the module it is in
 * and every module that imports reach (helpers, other flows it calls), or from its `browser`
 * option. Absent where that is not known: no engine, or a configuration that did not resolve. */
export type BrowserUse = { flows: string[]; tests: string[] };

/** What each browser takes on disk once installed, when status does not say. */
export const HEADLESS_MB = 210;
export const CHROMIUM_MB = 380;
export const sizes = (status: BrowserStatus | null) => ({ headless: status?.headless?.sizeMb ?? HEADLESS_MB, chromium: status?.chromium?.sizeMb ?? CHROMIUM_MB });

/** Whether a validation of `target` (a flow id, or all flows) or a load run of `test` starts a browser. */
export function usesBrowser(use: BrowserUse | null | undefined, run: { validate: boolean; target?: string | null; test?: string | null }): boolean {
  if (!use?.flows.length) return false;
  if (!run.validate) return !!run.test && use.tests.includes(run.test);
  const target = run.target ?? "";
  return target === "" || target.startsWith("all-") ? true : use.flows.includes(target);
}

/** Whether a validation of `target` (a flow id, or all flows) may drive a browser, so that its
 * browser options (Show browser, the page size) apply. When the engine's check could not say
 * which flows drive one, they may: the options are better shown needlessly than hidden wrongly. */
export function validationBrowser(use: BrowserUse | null | undefined, target: string): boolean {
  if (!use) return true;
  return target === "" || target.startsWith("all-") ? use.flows.length > 0 : use.flows.includes(target);
}

/** What is missing: support itself (headless runs fail), only full Chromium (headed runs fail),
 * usable browser servers (`BT_BROWSER_ENDPOINT` is set to a value the engine refuses, which no
 * install mends), or nothing. */
export type Need = "none" | "support" | "chromium" | "endpoint";
/** Runs use browser servers elsewhere: nothing needs installing here, and Show browser has no effect. */
export const external = (status: BrowserStatus | null | undefined) => !!status?.endpoint && !status.endpoint.error && (status.endpoint.count ?? 0) > 0;
export function need(status: BrowserStatus, headed: boolean): Need {
  if (external(status)) return "none";
  if (status.endpoint?.error) return "endpoint";
  if (!status.ready) return "support";
  return headed && status.missingHeaded ? "chromium" : "none";
}

/** What turning Show browser on does with browser servers elsewhere: nothing, said once. */
export const headedNote = (status: BrowserStatus | null) => external(status) ? "Show browser has no effect: the browsers run on the servers BT_BROWSER_ENDPOINT names, which decide whether they have a window" : "";

/** The browser servers, as the settings show them. */
export function endpointText(status: BrowserStatus | null): string {
  const endpoint = status?.endpoint;
  if (!endpoint) return "";
  if (endpoint.error) return `not usable: ${endpoint.error}`;
  const count = endpoint.count ?? 0;
  return `${count} ${count === 1 ? "server" : "servers"} from ${endpoint.source ?? "BT_BROWSER_ENDPOINT"}: browser flows run there, nothing needs installing here`;
}

/** Turning Show browser on offers full Chromium when only the headless shell is there. */
export const offersChromium = (status: BrowserStatus | null, turningOn: boolean) => turningOn && !!status && need(status, true) === "chromium";

/** What to install: the headless shell only, or full Chromium too (`--headless-only` or not). */
export type Choice = "headless" | "chromium";
/** What brought the notice up, and what it starts again once support is there. */
export type Pending = { validate: boolean; test: string | null } | null;

export type SupportPhase = "idle" | "missing" | "installing" | "installed" | "failed" | "cancelled";
export type SupportState = {
  phase: SupportPhase;
  status: BrowserStatus | null;
  need: Need;
  choice: Choice | null;
  /** The install's output, the latest last (at most `KEPT`). */
  lines: string[];
  /** bt's own message of a failed install or status. */
  error: string | null;
  pending: Pending;
};
export const KEPT = 200;
export const idle = (): SupportState => ({ phase: "idle", status: null, need: "none", choice: null, lines: [], error: null, pending: null });

export type SupportEvent =
  /** A status arrived, for a run (`headed` or not) that may wait on it. */
  | { type: "status"; status: BrowserStatus; headed: boolean; pending?: Pending }
  | { type: "install"; choice: Choice }
  | { type: "line"; line: string }
  | { type: "done"; ok: boolean; cancelled: boolean; error?: string | null }
  | { type: "dismiss" };

export function reduce(state: SupportState, event: SupportEvent): SupportState {
  switch (event.type) {
    case "status": {
      // An install in progress keeps its notice; a new status only updates what it shows.
      if (state.phase === "installing") return { ...state, status: event.status };
      const missing = need(event.status, event.headed);
      if (missing === "none") return state.phase === "installed" ? { ...state, status: event.status, need: "none" } : { ...idle(), status: event.status };
      return { ...state, phase: "missing", status: event.status, need: missing, error: null, lines: [], pending: event.pending === undefined ? state.pending : event.pending };
    }
    case "install":
      if (state.phase === "installing") return state;
      return { ...state, phase: "installing", choice: event.choice, lines: [], error: null };
    case "line":
      if (state.phase !== "installing") return state;
      return { ...state, lines: [...state.lines, event.line].slice(-KEPT) };
    case "done":
      if (state.phase !== "installing") return state;
      if (event.cancelled) return { ...state, phase: "cancelled" };
      if (!event.ok) return { ...state, phase: "failed", error: event.error || "The install failed." };
      return { ...state, phase: "installed", need: "none", error: null };
    case "dismiss":
      return state.phase === "installing" ? state : { ...idle(), status: state.status };
  }
}

/** The percentage of the download under way, from Playwright's progress lines (`… 42% of 110 MiB`). */
export function progress(lines: string[]): number | null {
  for (let i = lines.length - 1; i >= 0; i--) {
    const found = /(\d{1,3})%/.exec(lines[i]);
    if (found) return Math.min(100, Number(found[1]));
    // A new download starts at nothing.
    if (/: downloading|^\s*(Installing|Downloading)\b/i.test(lines[i])) return null;
  }
  return null;
}

/** Where things came from, as people read it. */
export function sourceLabel(source: string | null | undefined): string {
  switch (source) {
    case "bundled": return "bundled with Studio";
    case "user": return "your folder";
    case "system": return "machine-wide";
    case "BT_BROWSER_DIR": return "BT_BROWSER_DIR";
    case "BT_NODE": return "BT_NODE";
    case "PATH": return "on PATH";
    default: return "";
  }
}

/** The command a choice runs, for the command line. */
export const installCommand = (choice: Choice) => choice === "headless" ? "bt browser install --headless-only" : "bt browser install";

/** What the notice says is missing. */
export function headline(state: SupportState): string {
  switch (state.phase) {
    case "missing": return state.need === "chromium" ? "Show browser needs full Chromium, which is not installed" : state.need === "endpoint" ? "The browser servers of BT_BROWSER_ENDPOINT are not usable" : "Browser support is not installed";
    case "installing": return state.choice === "chromium" ? "Installing browser support with full Chromium…" : "Installing browser support…";
    case "installed": return "Browser support is installed";
    case "failed": return "Browser support could not be installed";
    case "cancelled": return "The install was cancelled";
    default: return "";
  }
}
