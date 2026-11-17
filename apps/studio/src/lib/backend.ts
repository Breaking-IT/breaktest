import { withTypeScript } from "./typescript-backend.ts";
import { httpBackend } from "./http-backend.ts";
// The Studio's link to the desktop shell. Inside Tauri it calls the Rust commands; in a plain
// browser (for interface work with `pnpm dev`) it falls back to a small stand-in.

import { parseDocument, isMap, isSeq, Document } from "yaml";
import { recIds, type Recorded, type RecordedStatus, type Variable } from "./recorded.ts";
import { largePlan } from "./large-plan.ts";
import { streamValidation } from "./mock-validation.ts";
import { parsed } from "./yaml-cache.ts";
import { includeCovers, includeEntries } from "./project-include.ts";
import { projectFlowFile } from "./app-menu.ts";

export type Diagnostic = { severity: "error" | "warning"; code: string; message: string; file: string; line: number; column: number; path: string };
/** `path` is the place inside `file`: relative to the project folder, empty for the plan file.
 * Top-level nodes carry the explorer `section` they belong to. */
export type OutlineNode = { /** The explorer's row identity, kept across checks (outline-edit.ts). */ uid?: number; disabled?: boolean; kind: string; label: string; detail: string; path: string[]; file?: string; section?: string; line: number; children: OutlineNode[] };
/** `root` is the project folder when the plan is a project's manifest (`breaktest.config.ts` or `breaktest.yaml`). */
export type Checked = { name: string | null; diagnostics: Diagnostic[]; outline: OutlineNode[]; tests: [string, boolean][]; root?: string | null };

/** Identifies a node across the files of a project: its file and its place in that file. */
export function nodeKey(node: { file?: string; path: string[] }): string {
  return (node.file ? `${node.file}:` : "") + node.path.join("/");
}
/** A file or folder beside the plan; `path` is relative to the listed folder. */
export type FileEntry = { name: string; path: string; dir: boolean; size: number; /** Milliseconds since 1970, when known. */ modified?: number | null; children: FileEntry[] };
/** The file tree as explorer nodes. Their path sets them apart from a flow that is a whole file. */
export function fileNodes(entries: FileEntry[]): OutlineNode[] {
  return entries.map((entry) => ({ kind: entry.dir ? "folder" : "file", label: entry.name, detail: entry.dir ? "" : String(entry.size), path: ["@file"], file: entry.path, section: "files", line: 1, children: fileNodes(entry.children) }));
}
export type Opened = { path: string; text: string; checked: Checked };

export type ResponseStats = {
  dnsMs: number | null; connectionMs: number | null; sslMs: number | null;
  source: string | null; destination: string | null; tlsVersion: string | null;
  reused: boolean; ttfbMs: number; waitMs?: number; overheadMs?: number; priorMs?: number; gapMs?: number; receiveMs: number; totalMs: number;
  encodedBytes: number; decodedBytes: number | null; compression: string | null;
};

export type Sample = {
  startMs?: number;
  transactionStartMs?: number | null;
  transactionId?: string | null;
  responseStats?: ResponseStats | null;
  type: "sample";
  sourcePath?: string[] | null;
  kind: "request" | "transaction";
  name: string;
  ok: boolean;
  status: number;
  ms: number;
  sent: number;
  received: number;
  transaction: string | null;
  error: string | null;
  url: string | null;
  requestHeaders: string | null;
  responseHeaders: string | null;
  responseBody: string | null;
  requestBody?: string | null;
  /** Validation runs: the request method as sent. */
  method?: string | null;
  /** Validation runs: size in bytes of the request body as sent (absent without a body). */
  requestBodySize?: number | null;
  /** Validation runs: `requestBody` holds only the first 64 KiB of a larger body. */
  requestBodyTruncated?: boolean | null;
  /** Validation runs: a body that is not UTF-8 text, as base64 (first 64 KiB); `requestBody` is then null. */
  requestBodyBase64?: string | null;
  protocol?: string | null;
  /** The `id` of the request (the wire name stays `rec`): its recording is in the store beside the plan. */
  rec?: string | null;
  /** The user's variables after the request (validation runs). */
  variables?: Variable[] | null;
};
export type TickRow = { kind: string; name: string; count: number; errors: number; avgMs: number; maxMs: number };
export type Tick = { type: "tick"; seconds: number; users: number; requests: number; errors: number; rows: TickRow[] };
export type SummaryRow = { kind: string; name: string; count: number; errors: number; avgMs: number; p50Ms: number; p95Ms: number; p99Ms: number; maxMs: number; perSecond: number; reasons: Record<string, number> };
export type Summary = { scriptErrors?: number; type: "summary"; seconds: number; requests: number; errors: number; rows: SummaryRow[]; startupMs: number | null; csv?: { rows?: number; error?: string } | null };
export type EngineEvent = { type: "diagnostic"; severity: "error"; name: string; message: string; sourcePath?: string[] | null } | { type: "phase"; message: string } | { type: "requestStart"; name: string } | Sample | Tick | Summary | { type: "engine"; path: string; pid: number } | { type: "flow"; name: string };

export type HarAnalysis = { requests: number; hosts: [string, number][]; uploads: string[]; explicitTransactions: boolean };
export type HarDelay = { mode: "asRecorded"; percent: number } | { mode: "fixed"; ms: number } | { mode: "random" | "gaussian"; minMs: number; maxMs: number } | { mode: "none" };
/** Which correlations a HAR import applies: rules unless `noRules`, generic candidates when `generic`, and the ids switched by hand. */
export type CorrelationChoice = { noRules: boolean; generic: boolean; skip: string[]; include: string[]; ruleFiles: string[] };
/** Profile variables for the think time: `min` and `max` with random and gaussian, `fixed` with fixed. They hold durations such as `5s`. */
export type ThinkVariables = { min: string; max: string; fixed: string };
export type HarOptions = { name: string; hosts: string[] | null; ignoreErrors: boolean; addIndex: boolean; idleSeconds: number; delay: HarDelay; thinkVariables?: ThinkVariables | null; uploads: "saveFiles" | "referenceOnly" | "recordedBody"; correlation?: CorrelationChoice; includeSecFetch?: boolean; recordIds?: boolean };
/** A value from a response that later requests send, and the extractor that takes it. */
export type CorrelationProposal = { id: string; rule: string; group: string; name: string; variable: string; value: string; source: number; sourceLabel: string; targets: number[]; targetLabels: string[]; generic: boolean; enabled: boolean; extract: Record<string, unknown> };
export type HarImported = { path: string; requests: number; transactions: number; notes: string[] };
/** A recording added to a project: `path` is the new flow file. */
export type HarProjectImported = HarImported & { flow: string };
/** A correlation rule file as stored: `data` is null while the file does not exist. */
export type StoredRules = { path: string; data: unknown; error?: string | null };
/** The built-in rules and the user's and project's own. */
export type RuleSet = { builtin: unknown; user: StoredRules; project: StoredRules | null };
/** One element of a JMX import that needs a look: names from the test plan down to it. */
export type ImportNote = { path: string; element: string; reason: string };
export type ImportReport = { requests: number; flows: number; review: ImportNote[]; unsupported: ImportNote[]; scripts: ImportScript[]; correlations?: string[] };
/** A script the import saved beside the plan; `file` is the original source. */
export type ImportScript = { file: string; language: string; lines: number; uses: number; status: string };
/** A script translated by a coding agent: its JavaScript file and text. */
export type TranslatedScript = { file: string; text: string };
/** A JMX opened by converting it: `path` is the new breaktest.config.ts beside the JMX. */
export type JmxImported = { path: string; summary: string; report: ImportReport };

export interface Backend {
  readScript(plan:string,reference:string):Promise<string>;
  writeScript(plan:string,reference:string,text:string,expected:string|null):Promise<string>;
  /** Asks for a script file name; the dialog opens in the `scripts` folder next to the plan. */
  pickSaveScript(plan:string):Promise<string|null>;
  pickCsv(): Promise<string | null>;
  /** A data or value file to copy into the project (CSV, YAML, JSON, XML or text). */
  pickDataFile(): Promise<string | null>;
  pickHar(): Promise<string | null>;
  pickJmx(): Promise<string | null>;
  jmxImport(path: string): Promise<JmxImported>;
  /** Coding-agent CLIs found on PATH (`codex`, `claude`). */
  agents(): Promise<string[]>;
  /** Translates an imported script with an agent and writes its JavaScript file. */
  translateScript(plan: string, file: string, language: string, agent: string): Promise<TranslatedScript>;
  pickSavePlan(suggested: string): Promise<string | null>;
  harAnalyze(path: string): Promise<HarAnalysis>;
  harImport(path: string, out: string, options: HarOptions): Promise<HarImported>;
  /** Proposed correlations of a HAR recording, for the wizard's review step. */
  harCorrelations(path: string, options: HarOptions): Promise<CorrelationProposal[]>;
  /** A custom correlation rule file (JSON). */
  pickRules(): Promise<string | null>;
  /** Adds a recording to the project of `manifest` as the flow `flow`. */
  harImportProject(path: string, manifest: string, flow: string, options: HarOptions): Promise<HarProjectImported>;
  /** What was recorded for the request with this `id` of the plan. */
  recordedRead(plan: string, id: string): Promise<Recorded>;
  /** The store of recordings against the plan as it is in the editor (`buffers` as for `check`). */
  recordedStatus(plan: string, buffers: Record<string, string>): Promise<RecordedStatus>;
  /** Removes the recordings no request names; returns their ids. */
  recordedClean(plan: string, buffers: Record<string, string>): Promise<string[]>;
  /** The user's and the project's rule files that exist, read after the built-in rules. */
  ruleFiles(project: string | null): Promise<string[]>;
  rulesLoad(project: string | null): Promise<RuleSet>;
  /** Checks and writes the user's or the project's rule file; returns its path. */
  rulesSave(scope: "user" | "project", project: string | null, data: unknown): Promise<string>;
  /** The values a rule finds in a sample response text. */
  rulesTest(rule: unknown, sample: string): Promise<string[]>;
  /** Starts the recording proxy; `include` and `exclude` are host lists, comma separated. */
  recordStart(port: number, include: string, exclude: string): Promise<{ address: string; caPath: string }>;
  /** Starts a transaction in the recording. */
  recordMark(name: string): Promise<void>;
  /** Requests recorded so far. */
  recordStatus(): Promise<number>;
  /** Stops the recording and writes it as a HAR file; returns its path. */
  recordStop(): Promise<string>;
  recordCancel(): Promise<void>;
  /** Converts pasted curl commands into a plan at `out`. */
  curlImport(text: string, out: string, name: string): Promise<HarImported>;
  initialPath(): Promise<string | null>;
  pickPlan(): Promise<string | null>;
  /** A project folder (one with a breaktest.config.ts or breaktest.yaml). */
  pickFolder(): Promise<string | null>;
  open(path: string): Promise<Opened>;
  /** Checks `plan` (a plan file or a project's manifest), reading `buffers` (unsaved text by
   * absolute file path) instead of those files on disk. */
  check(plan: string, buffers: Record<string, string>): Promise<Checked>;
  readFile(path: string): Promise<string>;
  /** Files and folders under a folder, folders first. */
  listFiles(dir: string): Promise<FileEntry[]>;
  deleteFile(path: string): Promise<void>;
  /** Asks a yes/no question before something that cannot be undone. */
  confirm(message: string): Promise<boolean>;
  save(path: string, text: string): Promise<void>;
  start(path: string, test: string | null, validate: boolean, csv: string | null, onError: string | null, thinkTime?: boolean): Promise<void>;
  stop(): Promise<void>;
  onEvent(handler: (event: EngineEvent) => void): void;
  onLog(handler: (line: string) => void): void;
  onExit(handler: (code: number | null) => void): void;
}

const inTauri = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

async function tauriBackend(): Promise<Backend> {
  const { invoke } = await import("@tauri-apps/api/core");
  const { listen } = await import("@tauri-apps/api/event");
  const dialog = await import("@tauri-apps/plugin-dialog");
  // The text each file had when it was last read or saved here: a save over a file that no
  // longer has it (the chat agent changed it on disk) is refused, as in the browser transport.
  const revisions = new Map<string, string>();
  const readFile = async (path: string) => { const text = await invoke<string>("read_file", { path }); revisions.set(path, text); return text; };
  return {
    readScript:(plan,reference)=>invoke("read_script",{plan,reference}),
    writeScript:(plan,reference,text,expected)=>invoke("write_script",{plan,reference,text,expected}),
    pickSaveScript:plan=>dialog.save({defaultPath:`${plan.replace(/[\\/][^\\/]*$/,"")}/scripts/script.js`,filters:[{name:"JavaScript",extensions:["js"]}]}),
    pickCsv: () => dialog.save({ defaultPath: `results-${Date.now()}.csv`, filters: [{ name: "CSV results", extensions: ["csv"] }] }),
    pickDataFile: async () => {
      const picked = await dialog.open({ multiple: false, filters: [{ name: "Data and value files", extensions: ["csv", "tsv", "txt", "yaml", "yml", "json", "xml"] }] });
      return typeof picked === "string" ? picked : null;
    },
    initialPath: () => invoke("initial_path"),
    pickPlan: async () => {
      const picked = await dialog.open({ multiple: false, filters: [{ name: "Plans", extensions: ["ts", "js", "yaml", "yml", "jmx"] }] });
      return typeof picked === "string" ? picked : null;
    },
    pickFolder: async () => {
      const picked = await dialog.open({ multiple: false, directory: true });
      return typeof picked === "string" ? picked : null;
    },
    pickHar: async () => {
      const picked = await dialog.open({ multiple: false, filters: [{ name: "HAR files", extensions: ["har"] }] });
      return typeof picked === "string" ? picked : null;
    },
    pickJmx: async () => {
      const picked = await dialog.open({ multiple: false, filters: [{ name: "JMeter test plans", extensions: ["jmx"] }] });
      return typeof picked === "string" ? picked : null;
    },
    jmxImport: (path) => invoke("jmx_import", { path }),
    agents: () => invoke("agent_list"),
    translateScript: (plan, file, language, agent) => invoke("translate_script", { plan, file, language, agent }),
    pickSavePlan: (suggested) => dialog.save({ defaultPath: suggested, filters: [{ name: "Plans", extensions: ["ts", "yaml", "yml"] }] }),
    harAnalyze: (path) => invoke("har_analyze", { path }),
    harImport: (path, out, options) => invoke("har_import", { path, out, options }),
    curlImport: (text, out, name) => invoke("curl_import", { text, out, name }),
    harCorrelations: (path, options) => invoke("har_correlations", { path, options }),
    recordStart: (port, include, exclude) => invoke("record_start", { port, include, exclude }),
    recordMark: (name) => invoke("record_mark", { name }),
    recordStatus: () => invoke("record_status"),
    recordStop: () => invoke("record_stop"),
    recordCancel: () => invoke("record_cancel"),
    pickRules: async () => {
      const picked = await dialog.open({ multiple: false, filters: [{ name: "Correlation rules", extensions: ["json"] }] });
      return typeof picked === "string" ? picked : null;
    },
    harImportProject: (path, manifest, flow, options) => invoke("har_import_project", { path, manifest, flow, options }),
    recordedRead: (plan, id) => invoke("recorded_read", { plan, id }),
    recordedStatus: (plan, buffers) => invoke("recorded_status", { plan, buffers }),
    recordedClean: (plan, buffers) => invoke("recorded_clean", { plan, buffers }),
    ruleFiles: (project) => invoke("rules_files", { project }),
    rulesLoad: (project) => invoke("rules_load", { project }),
    rulesSave: (scope, project, data) => invoke("rules_save", { scope, project, data }),
    rulesTest: (rule, sample) => invoke("rules_test", { rule, sample }),
    open: async (path) => { const opened = await invoke<Opened>("open_plan", { path }); revisions.set(opened.path, opened.text); return opened; },
    check: (plan, buffers) => invoke("check_files", { plan, buffers }),
    readFile,
    listFiles: (dir) => invoke("list_files", { dir }),
    deleteFile: async (path) => { await invoke("delete_file", { path }); revisions.delete(path); },
    confirm: (message) => dialog.ask(message, { kind: "warning" }),
    save: async (path, text) => { await invoke("save_plan", { path, text, expected: revisions.get(path) ?? null }); revisions.set(path, text); },
    start: (path, test, validate, csv, onError, thinkTime = false) => invoke("start", { path, test, validate, csv, onError, thinkTime, insecure: false }),
    stop: () => invoke("stop"),
    onEvent: (handler) => void listen<EngineEvent>("bt-event", (e) => handler(e.payload)),
    onLog: (handler) => void listen<string>("bt-log", (e) => handler(e.payload)),
    onExit: (handler) => void listen<number | null>("bt-exit", (e) => handler(e.payload)),
  };
}

// ---- Stand-in for a plain browser -------------------------------------------------------

const PREVIEW_PROJECT = "preview-project";
/** `?ts` in the address opens this TypeScript project instead: a config and two flow files. */
const TS_PREVIEW = "ts-preview";
const tsPreviewFiles = (): Map<string, string> => new Map([
  [`${TS_PREVIEW}/breaktest.config.ts`, `import { defineProject } from "breaktest";
import { browse } from "./flows/browse";
import { checkout } from "./flows/checkout";

export default defineProject({
    name: "Shop",
    profiles: { local: { default: true, http: { baseUrl: "http://localhost:8080" } } },
    tests: {
        load: { duration: "1m", flows: [{ flow: browse, loops: 1 }, { flow: checkout, loops: 1 }] },
    },
});
`],
  [`${TS_PREVIEW}/flows/browse.ts`, `import { flow } from "breaktest";

export const browse = flow({ name: "Browse" }, async (vu) => {
    await vu.transaction("Open homepage", async () => {
        await vu.get("/api/home", { id: "p3c6", name: "Homepage", query: { lang: "en" }, extract: { csrf: { from: "body", jsonpath: "$.csrf" } } });
        await vu.sleep({ random: { min: "1s", max: "3s" } });
    });
    await vu.get("/api/cart", { name: "Cart", headers: { "X-CSRF": "t-0a11" }, query: { user: "7" } });
});
`],
  [`${TS_PREVIEW}/flows/checkout.ts`, `import { flow } from "breaktest";

export const checkout = flow({ name: "Purchase" }, async (vu) => {
    await vu.post("/api/checkout", { id: "c7d2", headers: { "Content-Type": "application/json" }, json: { email: "anna@example.com" }, check: { status: 201 } });
});
`],
]);
const tsPreviewEntries = (files: Map<string, string>): FileEntry[] => {
  const entry = (path: string): FileEntry => ({ name: path.split("/").pop()!, path: path.slice(TS_PREVIEW.length + 1), dir: false, size: files.get(path)!.length, children: [] });
  const flows = [...files.keys()].filter((f) => f.startsWith(`${TS_PREVIEW}/flows/`)).sort().map(entry);
  return [{ name: "flows", path: "flows", dir: true, size: 0, children: flows }, entry(`${TS_PREVIEW}/breaktest.config.ts`)];
};

const EXAMPLE = `# Example plan (browser preview: nothing is sent anywhere)
version: 3
name: Shop
description: Browsing and checkout

tests:
  load:
    duration: 10m
    profile: acceptance
    flows:
      - flow: browse
        name: Browsers
        stages:
          - {users: 10, ramp: 30s, hold: 2m}
          - {users: 20, ramp: 1m}
        pacing: 15s
      - flow: checkout
        model: open
        stages:
          - {rate: 6/min, ramp: 10m}
        arrivals: random
        maxUsers: 20
  smoke:
    duration: 1m
    flows:
      - {flow: browse, loops: 1}
      - {flow: checkout, loops: 1}

profiles:
  local:
    default: true
    http:
      baseUrl: http://localhost:8080
    headers:
      User-Agent: BreakTest
    variables:
      tenant: demo
    files:
      - data/users.csv
  acceptance:
    http:
      baseUrl: https://shop.acceptance.example
      responseTimeout: 30s
    headers:
      User-Agent: BreakTest

shared:
  headers:
    api: {Accept: application/json}
    json: {Content-Type: application/json}
  transactions:
    home:
      steps:
        - transaction:
            name: Open homepage
            steps:
              - request: {path: /api/home, useHeaders: [api]}
              - request: {path: /api/categories, useHeaders: [api]}

flows:
  browse:
    name: Browse
    steps:
      - transaction:
          name: Open homepage
          steps:
            - request:
                name: Homepage content
                path: /api/home
                id: p3c6
                assert:
                  - status: 200
            - request:
                name: Categories
                path: /api/categories
                id: zz99
                headers: {X-CSRF: t-0a11}
      - think: 2s
      - request:
          path: /api/products
          useHeaders: [api]
  checkout:
    name: Purchase
    onError: continue
    overrides:
      http: {responseTimeout: 120s}
    steps:
      - request:
          name: Pay
          method: POST
          path: /api/checkout
          id: c7d2
          useHeaders: [api, json]
          body:
            json:
              email: anna@example.com
`;

// `?large=<requests>` in the address opens a generated plan of that many requests instead, for
// measuring the studio on large plans.
const LARGE = Number(new URLSearchParams(globalThis.location?.search ?? "").get("large")) || 0;
const SAMPLE = LARGE > 0 ? largePlan(LARGE) : EXAMPLE;
// `?stream=<requests>` (and `?large`) makes the preview's validation take its time: that many
// requests, in transactions, arriving one after the other.
const STREAM = Number(new URLSearchParams(globalThis.location?.search ?? "").get("stream")) || LARGE;

export function previewOutline(doc: Document, text?: string): OutlineNode[] {
  const lines = new LineIndex(text ?? doc.toString());
  const at = (node: any) => lines.lineOf(node?.range?.[0] ?? 0);
  const steps = (node: unknown, base: string[]): OutlineNode[] => {
    if (!isSeq(node)) return [];
    return node.items.flatMap((item, index) => {
      if (!isMap(item)) return [];
      const pair = item.items.find(pair => String(pair.key) !== "enabled");
      if (!pair) return [];
      const kind = String(pair.key), value = pair.value;
      const path = [...base, String(index), kind];
      const get = (key: string) => isMap(value) ? value.get(key) : undefined;
      const children = kind === 'once' ? steps(value, path) : isMap(value) ?
        ['steps', 'then', 'else'].flatMap(key => steps(value.get(key, true), [...path,key])) : [];
      const options = isMap(value) ? value.get('options', true) : undefined;
      if (isSeq(options)) options.items.forEach((option,i) => {if(isMap(option))children.push(...steps(option.get('steps',true),[...path,'options',String(i),'steps']));});
      const label = String(get('name') ?? get('path') ?? get('variable') ?? (typeof (value as any)?.value === 'string' ? (value as any).value : kind));
      return [{disabled:item.get('enabled') === false,kind,label,detail:kind === 'request' ? `${get('method') ?? 'GET'} ${get('path') ?? get('url') ?? ''}` : '',path,line:at(item),children}];
    });
  };
  // The engine's order and node kinds: flows, shared transactions, tests, shared header sets,
  // profiles, each with the explorer section it belongs to.
  const out: OutlineNode[] = [];
  const flows = doc.get('flows', true);
  if (isMap(flows)) for (const pair of flows.items) {
    const id = String(pair.key), flow = pair.value;
    if (!isMap(flow)) continue;
    const path = ['flows', id];
    out.push({kind:'flow',section:'flows',label:String(flow.get('name') ?? id),detail:id,path,line:at(pair.key),children:['setup','steps','teardown'].flatMap(key=>steps(flow.get(key,true),[...path,key]))});
  }
  const transactions = doc.getIn(['shared','transactions'], true);
  if (isMap(transactions)) for (const pair of transactions.items) {
    const id = String(pair.key), path = ['shared','transactions',id];
    out.push({kind:'fragment',section:'shared',label:id,detail:'',path,line:at(pair.key),children:isMap(pair.value)?steps(pair.value.get('steps',true),[...path,'steps']):[]});
  }
  const tests=doc.get('tests',true);
  if(isMap(tests))for(const pair of tests.items){
    const id=String(pair.key), test=pair.value;
    const entries=isMap(test)?test.get('flows',true):undefined;
    const children:OutlineNode[]=isSeq(entries)?entries.items.flatMap((entry,i)=>{
      if(!isMap(entry))return [];
      const stages=(entry.toJSON() as any)?.stages;
      const open=entry.get('model')==='open';
      const detail=open?'open':`${Array.isArray(stages)&&stages.length?Math.max(...stages.map((s:any)=>Number(s?.users??0))):1} users`;
      return [{kind:'workload',label:String(entry.get('name')??entry.get('flow')??'Flow'),detail,path:['tests',id,'flows',String(i)],line:at(entry),children:[]}];
    }):[];
    out.push({kind:'test',section:'tests',label:id,detail:isMap(test)?String(test.get('duration')??''):'',path:['tests',id],line:at(pair.key),children});
  }
  const headers=doc.getIn(['shared','headers'],true);
  if(isMap(headers))for(const pair of headers.items){const id=String(pair.key);out.push({kind:'headerProfile',section:'shared',label:id,detail:`${isMap(pair.value)?pair.value.items.length:0} headers`,path:['shared','headers',id],line:at(pair.key),children:[]});}
  const profiles=doc.get('profiles',true);
  if(isMap(profiles))for(const pair of profiles.items){const id=String(pair.key);out.push({kind:'profile',section:'profiles',label:id,detail:isMap(pair.value)&&pair.value.get('default')===true?'default':'',path:['profiles',id],line:at(pair.key),children:[]});}
  return out;
}

class LineIndex {
  private starts: number[] = [0];
  constructor(text: string) {
    for (let i = 0; i < text.length; i++) if (text[i] === "\n") this.starts.push(i + 1);
  }
  lineOf(offset: number): number {
    let low = 0;
    let high = this.starts.length - 1;
    while (low < high) {
      const mid = (low + high + 1) >> 1;
      if (this.starts[mid] <= offset) low = mid;
      else high = mid - 1;
    }
    return low + 1;
  }
}

let previewRules: unknown = null;

/** What the real importer says about think time variables (browser preview only). */
function previewThinkNotes(options: HarOptions): string[] {
  const names = options.thinkVariables;
  const delay = options.delay;
  if (!names || (delay.mode !== "fixed" && delay.mode !== "random" && delay.mode !== "gaussian")) return [];
  const text = (ms: number) => (ms >= 1000 && ms % 1000 === 0 ? `${ms / 1000}s` : `${ms}ms`);
  const list = delay.mode === "fixed" ? `\`${names.fixed}\` (${text(delay.ms)})` : `\`${names.min}\` (${text(delay.minMs)}) and \`${names.max}\` (${text(delay.maxMs)})`;
  return [`the pause between transactions is set by the profile variables ${list}; change them there or per profile (durations, e.g. 5s or 1500ms)`];
}

function previewBackend(): Backend {
  const scripts=new Map<string,string>();
  // The preview's files beside the plan, kept in memory: imported and created files show up.
  const files=new Map<string,string>([["data/users.csv","email,password\nanna@example.com,secret\nbob@example.com,hunter2\n"],["data/products.csv","sku;name\nA1;\"Lamp; small\"\n"]]);
  const listed=():FileEntry[]=>{
    const root:FileEntry[]=[];
    for(const [path,text] of [...files].sort(([a],[b])=>a.localeCompare(b))){
      const parts=path.split("/");let level=root;
      parts.forEach((name,i)=>{
        const at=parts.slice(0,i+1).join("/");
        let entry=level.find(e=>e.path===at);
        if(!entry){entry={name,path:at,dir:i<parts.length-1,size:i<parts.length-1?0:text.length,children:[]};level.push(entry);}
        level=entry.children;
      });
    }
    return [...root.filter(e=>e.dir),...root.filter(e=>!e.dir),{ name: "preview.yaml", path: "preview.yaml", dir: false, size: SAMPLE.length, children: [] }];
  };
  let onEvent: (event: EngineEvent) => void = () => {};
  let onExit: (code: number | null) => void = () => {};
  let timer: ReturnType<typeof setInterval> | undefined;
  let stopStream: (() => void) | undefined;
  const check = (text: string): Checked => {
    const doc = parsed(text);
    const lines = new LineIndex(text);
    const diagnostics: Diagnostic[] = doc.errors.map((e) => ({ severity: "error", code: "yaml-syntax", message: e.message.split("\n")[0], file: "preview.yaml", line: lines.lineOf(e.pos[0]), column: 1, path: "" }));
    const tests = doc.get("tests", true);
    return {
      name: String(doc.get("name") ?? "") || null,
      diagnostics,
      outline: doc.errors.length ? [] : previewOutline(doc, text),
      tests: isMap(tests) ? tests.items.map((p) => [String((p.key as any).value), true]) : [],
    };
  };
  // `?project` in the address opens a project folder instead: breaktest.yaml with the tests
  // and profiles, and the flows as files of their own.
  const project = new Map<string, string>([
    [`${PREVIEW_PROJECT}/breaktest.yaml`, EXAMPLE.replace(/\nflows:\n[\s\S]*$/, "\n").replace("\ndescription: Browsing and checkout\n", "\ndescription: Browsing and checkout\ninclude: [flows/, shared/headers/, shared/transactions/]\n")],
    [`${PREVIEW_PROJECT}/flows/browse.yaml`, "name: Browse\nsteps:\n  - request: {name: Homepage, path: /api/home, id: p3c6}\n  - think: 2s\n"],
    [`${PREVIEW_PROJECT}/flows/checkout.yaml`, "name: Purchase\nsteps:\n  - request: {name: Pay, method: POST, path: /api/checkout, useHeaders: [client], id: c7d2}\n"],
    [`${PREVIEW_PROJECT}/shared/headers/client.yaml`, "Accept: application/json\nX-Api-Version: \"2\"\nContent-Type: application/json\n"],
  ]);
  const manifest = `${PREVIEW_PROJECT}/breaktest.yaml`;
  const checkProject = (buffers: Record<string, string>): Checked => {
    const text = (file: string) => buffers[file] ?? project.get(file) ?? "";
    const checked = check(text(manifest));
    const relocate = (node: OutlineNode, file: string): OutlineNode => ({ ...node, file, path: node.path.slice(2), children: node.children.map((child) => relocate(child, file)) });
    // Only what the manifest includes is read; a file it leaves out is a warning.
    const entries = includeEntries(text(manifest));
    const included = (file: string) => includeCovers(entries, file.slice(PREVIEW_PROJECT.length + 1));
    for (const file of [...project.keys()].filter((f) => /\/(flows|shared\/headers|shared\/transactions)\/[^/]+\.ya?ml$/.test(f) && !included(f))) {
      checked.diagnostics.push({ severity: "warning", code: "not-included", message: `\`${file.slice(PREVIEW_PROJECT.length + 1)}\` is not included by breaktest.yaml, so it is not read`, file: manifest, line: 1, column: 1, path: "include" });
    }
    for (const file of [...project.keys()].filter((f) => f.startsWith(`${PREVIEW_PROJECT}/flows/`) && included(f))) {
      const id = file.replace(/^.*\/|\.yaml$/g, "");
      const doc = parseDocument(text(file));
      if (doc.errors.length) continue;
      const [flow] = previewOutline(new Document({ flows: { [id]: doc.toJS() } }));
      if (flow) checked.outline.unshift({ ...relocate(flow, file.slice(PREVIEW_PROJECT.length + 1)), section: "flows" });
    }
    // A shared header set file is the whole set: its keys are the header names.
    for (const file of [...project.keys()].filter((f) => f.startsWith(`${PREVIEW_PROJECT}/shared/headers/`) && included(f))) {
      const doc = parseDocument(text(file));
      if (doc.errors.length) continue;
      const count = isMap(doc.contents) ? doc.contents.items.length : 0;
      checked.outline.push({ kind: "headerProfile", section: "shared", label: file.replace(/^.*\/|\.yaml$/g, ""), detail: `${count} headers`, path: [], file: file.slice(PREVIEW_PROJECT.length + 1), line: 1, children: [] });
    }
    return { ...checked, root: PREVIEW_PROJECT };
  };
  const tsPreview = tsPreviewFiles();
  const names = ["Homepage content", "Categories", "Products"];
  let recorded = 0;
  // The preview's store of recordings: one a request of the sample plan uses, one nothing uses.
  const store = new Map<string, Recorded>([
    ["p3c6", { version: 1, id: "p3c6", source: "shop.har", startedAt: "2026-11-10T10:00:00.000Z",
      request: { method: "GET", url: "http://localhost:8080/api/home?lang=en", httpVersion: "HTTP/1.1", headers: ["Host: localhost:8080", "User-Agent: Mozilla/5.0 Chrome/131", "Accept: application/json", "Accept-Language: en-GB"], body: null },
      response: { status: 200, statusText: "OK", httpVersion: "HTTP/1.1", headers: ["Content-Type: application/json", "Date: Tue, 10 Nov 2026 10:00:00 GMT", "X-Shop-Version: 41", "Content-Length: 118"], body: { mimeType: "application/json", size: 118, text: '{"user":{"id":7,"name":"anna"},"categories":["shoes","hats"],"csrf":"t-0a11","banner":{"title":"Autumn sale","until":"2026-11-30"}}' } },
      timings: { total: 48.2, dns: 1.1, connect: 9.4, send: 0.3, wait: 31.0, receive: 6.4 } }],
    ["c7d2", { version: 1, id: "c7d2", source: "shop.har", startedAt: "2026-11-10T10:00:04.000Z",
      request: { method: "POST", url: "http://localhost:8080/api/checkout", httpVersion: "HTTP/2", headers: [":authority: localhost:8080", "Accept: application/json", "Content-Type: application/json", "Cookie: session=s-41ab"], body: { mimeType: "application/json", size: 28, text: '{"email":"anna@example.com"}' } },
      response: { status: 201, statusText: "Created", httpVersion: "HTTP/2", headers: ["Content-Type: application/json", "Location: /api/orders/ORD-778899", "Set-Cookie: cart=; Max-Age=0; Path=/"], body: { mimeType: "application/json", size: 74, text: '{"order":{"orderId":"ORD-778899","total":59.95},"message":"Thank you, anna"}' } },
      timings: { total: 120.4, send: 0.4, wait: 110.2, receive: 9.8 } }],
    ["r5e9", { version: 1, id: "r5e9", source: "shop.har", request: { method: "GET", url: "http://localhost:8080/api/old", headers: [], body: null }, response: { status: 200, headers: [], body: { mimeType: "image/png", size: 20480, binary: true } } }],
  ]);
  const previewStatus = (buffers: Record<string, string>): RecordedStatus => {
    const used = recIds(Object.values(buffers)[0] ?? SAMPLE);
    return { dir: "preview.recorded", stored: [...store.keys()].map((id) => [id, id === "p3c6" ? 913 : id === "c7d2" ? 1204 : 20811]), orphaned: [...store.keys()].filter((id) => !used.includes(id)), missing: [...new Set(used)].filter((id) => !store.has(id)), shared: [...new Set(used.filter((id, i) => used.indexOf(id) !== i))], planErrors: false };
  };
  return {
    readScript:async (_plan,reference)=>{if(!scripts.has(reference))throw new Error("Script file not found in browser preview");return scripts.get(reference)!;},
    writeScript:async (_plan,reference,text,expected)=>{if(expected===null&&scripts.has(reference))throw new Error("File exists");if(expected!==null&&scripts.get(reference)!==expected)throw new Error("File changed");scripts.set(reference,text);return reference;},
    pickSaveScript:async(_plan)=>`scripts/preview-${scripts.size+1}.js`,
    pickCsv: async () => "preview-results.csv",
    pickDataFile: async () => "/elsewhere/customers.csv",
    initialPath: async () => new URLSearchParams(location.search).has("ts") ? `${TS_PREVIEW}/breaktest.config.ts` : new URLSearchParams(location.search).has("project") ? manifest : "preview.yaml",
    pickPlan: async () => "preview.yaml",
    pickFolder: async () => "preview.yaml",
    pickHar: async () => "recording.har",
    pickJmx: async () => "shop.jmx",
    jmxImport: async () => ({ path: "shop-plan/plan.yaml", summary: "3 requests in 2 flows; 1 to review, 1 script to translate", report: { requests: 3, flows: 2, review: [
      { path: "Test Plan / Browse / Products", element: "ResponseAssertion", reason: "checks on `response_message` are not converted" },
      { path: "Test Plan / Purchase / Pay / Sign", element: "JSR223PreProcessor", reason: "the script is not translated yet; its placeholder fails" },
    ], unsupported: [{ path: "Test Plan / Browse / Socket", element: "OpenWebSocketSampler", reason: "outside what the engine does (HTTP only)" }], scripts: [{ file: "scripts/sign-1a2b3c4d.groovy", language: "groovy", lines: 12, uses: 1, status: "untranslated" }] } }),
    agents: async () => ["claude", "codex"],
    translateScript: async (_plan, file) => {
      await new Promise((resolve) => setTimeout(resolve, 600));
      const js = file.replace(/\.[^.]+$/, ".js");
      const text = `// Translated from ${file.slice(8)} by Claude Code. Review it, then validate the plan.\nlog.info("signed");\n`;
      scripts.set(js, text);
      return { file: js, text };
    },
    pickSavePlan: async (suggested) => suggested,
    harAnalyze: async () => ({ requests: 42, hosts: [["shop.example.com", 31], ["api.example.com", 8], ["cdn.example.net", 3]], uploads: ["photo.png"], explicitTransactions: false }),
    harImport: async (_path, out, options) => ({ path: out, requests: 39, transactions: 4, notes: ["3 request(s) were answered from the browser cache or never sent, and are left out", ...previewThinkNotes(options)] }),
    harCorrelations: async (_path, options) => [
      { id: "aspnet-viewstate@3:1", rule: "aspnet-viewstate", group: "ASP.NET", name: "ASP.NET ViewState", variable: "aspnet_viewstate", value: "/wEPDwUKMTY3NzE5MjIzOWRk", source: 3, sourceLabel: "GET /login.aspx", targets: [4], targetLabels: ["POST /login.aspx"], generic: false, enabled: true, extract: { regex: "(?i)<input…" } },
      { id: "oauth-access-token@7:1", rule: "oauth-access-token", group: "OAuth", name: "OAuth access token", variable: "oauth_access_token", value: "eyJhbGciOiJIUzI1NiJ9.e30.sig", source: 7, sourceLabel: "POST /oauth/token", targets: [8, 9, 12], targetLabels: ["GET /api/cart", "GET /api/orders", "POST /api/orders"], generic: false, enabled: true, extract: { jsonpath: "$.access_token" } },
      ...(options.correlation?.ruleFiles.length ? [{ id: "shop-cart@9:1", rule: "shop-cart", group: "Custom", name: "Cart id", variable: "cart_id", value: "C-12345678", source: 9, sourceLabel: "GET /api/cart", targets: [12], targetLabels: ["POST /api/orders"], generic: false, enabled: true, extract: { regex: "x-cart: (\\w+)", from: "headers" } }] : []),
      { id: "generic-JSON:$.order.orderId@12", rule: "generic", group: "Generic", name: "JSON `orderId`", variable: "orderId", value: "ORD-778899", source: 12, sourceLabel: "POST /api/orders", targets: [13], targetLabels: ["GET /api/orders/ORD-778899"], generic: true, enabled: false, extract: { jsonpath: "$.order.orderId" } },
    ],
    pickRules: async () => "my-rules.json",
    recordedRead: async (_plan, id) => { const found = store.get(id); if (!found) throw new Error(`cannot read preview.recorded/${id}.json: no such file`); return found; },
    recordedStatus: async (_plan, buffers) => previewStatus(buffers),
    recordedClean: async (_plan, buffers) => { const orphaned = previewStatus(buffers).orphaned; orphaned.forEach((id) => store.delete(id)); return orphaned; },
    harImportProject: async (_path, manifest, flow, options) => ({ path: `${manifest.replace(/[^/]*$/, "")}${projectFlowFile(manifest, flow)}`, flow, requests: 39, transactions: 4, notes: [...previewThinkNotes(options), `added as flow \`${flow}\``] }),
    ruleFiles: async () => [],
    rulesLoad: async (project) => ({ builtin: { groups: [{ name: "OAuth", rules: [{ id: "oauth-access-token", name: "OAuth access token", variableName: "oauth_access_token", extractorType: "JSON_PATH", responseField: "BODY", expression: "$.access_token" }] }, { name: "ASP.NET", rules: [{ id: "aspnet-viewstate", name: "ASP.NET ViewState", variableName: "aspnet_viewstate", extractorType: "REGEX", responseField: "BODY", expression: "name=\"__VIEWSTATE\" value=\"([^\"]+)\"", template: "$1$" }] }] }, user: { path: "~/.bt/correlation-rules.json", data: previewRules }, project: project ? { path: `${project}/correlation-rules.json`, data: null } : null }),
    rulesSave: async (scope, project, data) => { if (scope === "user") previewRules = data; return scope === "user" ? "~/.bt/correlation-rules.json" : `${project}/correlation-rules.json`; },
    rulesTest: async (rule, sample) => { const r = rule as { expression: string }; try { return [...sample.matchAll(new RegExp(r.expression.replace(/^\(\?i\)/, ""), "g"))].map((m) => m[1] ?? m[0]).slice(0, 5); } catch (error) { throw String(error); } },
    recordStart: async (port) => ((recorded = 0), { address: `127.0.0.1:${port}`, caPath: "~/.bt/recorder-ca/ca.pem" }),
    recordMark: async () => {},
    recordStatus: async () => (recorded += 3),
    recordStop: async () => "recording.har",
    recordCancel: async () => {},
    curlImport: async (text, out) => ({ path: out, requests: Math.max(1, (text.match(/(^|[\s;&])curl\s/g) ?? []).length), transactions: 1, notes: [] }),
    open: async (path) => path === manifest ? { path, text: project.get(manifest)!, checked: checkProject({}) } : { path, text: SAMPLE, checked: check(SAMPLE) },
    check: async (plan, buffers) => plan === manifest ? checkProject(buffers) : check(buffers[plan] ?? SAMPLE),
    readFile: async (path) => {
      if (tsPreview.has(path)) return tsPreview.get(path)!;
      if (project.has(path)) return project.get(path)!;
      if (path === "/elsewhere/customers.csv") return "email,firstName\ncarla@example.com,Carla\n";
      if (path === "preview.yaml") return SAMPLE;
      const text = files.get(path.replace(/^\.?\//, ""));
      if (text === undefined) throw new Error(`${path} does not exist in the browser preview`);
      return text;
    },
    listFiles: async (folder) => folder === TS_PREVIEW ? tsPreviewEntries(tsPreview) : folder === PREVIEW_PROJECT ? [{ name: "flows", path: "flows", dir: true, size: 0, children: [...project.keys()].filter((f) => f.includes("/flows/")).map((f) => ({ name: f.split("/").pop()!, path: f.slice(PREVIEW_PROJECT.length + 1), dir: false, size: project.get(f)!.length, children: [] })) }, { name: "shared", path: "shared", dir: true, size: 0, children: [{ name: "headers", path: "shared/headers", dir: true, size: 0, children: [...project.keys()].filter((f) => f.includes("/shared/headers/")).map((f) => ({ name: f.split("/").pop()!, path: f.slice(PREVIEW_PROJECT.length + 1), dir: false, size: project.get(f)!.length, children: [] })) }] }, { name: "breaktest.yaml", path: "breaktest.yaml", dir: false, size: project.get(manifest)!.length, children: [] }] : listed(),
    deleteFile: async (path) => { files.delete(path.replace(/^\.?\//, "")); },
    confirm: async (message) => window.confirm(message),
    save: async (path, text) => { if (tsPreview.has(path)) { tsPreview.set(path, text); return; } if (path.startsWith(`${PREVIEW_PROJECT}/`)) { project.set(path, text); return; } if (path !== "preview.yaml") files.set(path.replace(/^\.?\//, ""), text); },
    start: async (_path, _test, validate, _csv, _onError, _thinkTime = false) => {
      clearInterval(timer);
      stopStream?.();
      if (validate && STREAM > 0) {
        stopStream = streamValidation((event) => onEvent(event), (code) => onExit(code), { requests: STREAM, stopOnError: _onError === "stopTest", thinkTime: _thinkTime });
        return;
      }
      if (validate) {
        onEvent({ type: "flow", name: "Browse" });
        names.forEach((name, i) =>
          onEvent({ type: "sample", kind: "request", startMs: [0, 1, 12][i], transactionId: i < 2 ? 'preview-home' : null,
            responseStats: { dnsMs: i === 0 ? 0.3 : null, connectionMs: i === 0 ? 0.5 : null, sslMs: null, source: '127.0.0.1:53000', destination: '127.0.0.1:8080', tlsVersion: null, reused: i > 0, ttfbMs: 2 + i * 3, waitMs: i === 0 ? 1.1 : 2 + i * 3, gapMs: i === 0 ? 0.1 : 0, receiveMs: 1 + i * 1.2, totalMs: 3 + i * 4.2, overheadMs: 0.2, encodedBytes: 11, decodedBytes: 11, compression: null }, name, ok: i !== 2, status: i === 2 ? 500 : 200, ms: 3 + i * 4.2, sent: 120, received: 300 + i * 80, transaction: i < 2 ? "Open homepage" : null, error: i === 2 ? "status 500" : null, url: `http://localhost:8080/api/${name.toLowerCase().split(" ")[0]}`, requestHeaders: "GET /api/home HTTP/1.1\r\nhost: localhost:8080\r\naccept: application/json\r\n\r\n", requestBody: i === 2 ? '{"email":"anna@example.com"}' : null, protocol: "HTTP/1.1", responseHeaders: (i === 2 ? "HTTP/1.1 500 Internal Server Error" : "HTTP/1.1 200 OK") + "\r\ncontent-type: application/json\r\ncontent-length: 11\r\n\r\n", responseBody: i === 0 ? '{"user":{"name":"anna","id":7},"categories":["shoes","bags","hats"],"csrf":"t-91f2","banner":{"title":"Autumn sale","until":"2026-11-30"}}' : '{"ok":true}',
            rec: i === 0 ? "p3c6" : null,
            sourcePath: new URLSearchParams(location.search).has("project") ? (i === 0 ? ["flows", "browse", "steps", "0", "request"] : null) : i < 2 ? ["flows", "browse", "steps", "0", "transaction", "steps", String(i), "request"] : ["flows", "browse", "steps", "2", "request"],
            method: i === 2 ? "POST" : "GET",
            variables: [{ name: "baseUrl", value: "http://localhost:8080", changed: false }, { name: "category", value: i === 0 ? "" : "shoes", changed: i === 1 }, { name: "csrf", value: "t-91f2", changed: i === 0 }, ...(i === 2 ? [{ name: "productIds", value: "[101, 102, 103, 104]\nsecond line", changed: true }] : []), { name: "userId", value: "7", changed: i === 0 }] }),
        );
        onEvent({ type: "summary", seconds: 0.1, requests: 3, errors: 1, startupMs: 2.1, rows: [] });
        onExit(1);
        return;
      }
      let second = 0;
      const totals = names.map(() => ({ count: 0, errors: 0 }));
      timer = setInterval(() => {
        second += 1;
        const rows = names.map((name, i) => {
          const count = 40 + Math.round(Math.random() * 20);
          const errors = i === 2 && Math.random() < 0.3 ? 1 : 0;
          totals[i].count += count;
          totals[i].errors += errors;
          return { kind: "request", name, count, errors, avgMs: 8 + i * 6 + Math.random() * 6, maxMs: 40 + Math.random() * 60 };
        });
        onEvent({ type: "tick", seconds: second, users: Math.min(20, second * 2), requests: totals.reduce((a, t) => a + t.count, 0), errors: totals.reduce((a, t) => a + t.errors, 0), rows });
        if (second >= 30) {
          clearInterval(timer);
          onEvent({ type: "summary", seconds: second, requests: totals.reduce((a, t) => a + t.count, 0), errors: totals.reduce((a, t) => a + t.errors, 0), startupMs: 2.1, rows: names.map((name, i) => ({ kind: "request", name, count: totals[i].count, errors: totals[i].errors, avgMs: 10 + i * 6, p50Ms: 9 + i * 5, p95Ms: 22 + i * 9, p99Ms: 41 + i * 12, maxMs: 90 + i * 20, perSecond: totals[i].count / second, reasons: {} })) });
          onExit(0);
        }
      }, 1000);
    },
    stop: async () => {
      clearInterval(timer);
      stopStream?.();
      onExit(null);
    },
    onEvent: (handler) => (onEvent = handler),
    onLog: () => {},
    onExit: (handler) => (onExit = handler),
  };
}

export const backend: Promise<Backend> = (inTauri ? tauriBackend() : httpBackend().then(api => { if (api) isPreview = false; return api ?? previewBackend(); })).then(withTypeScript);
export let isPreview = !inTauri;

export const isDesktop = inTauri;
