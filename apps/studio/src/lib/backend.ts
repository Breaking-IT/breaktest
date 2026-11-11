// The Studio's link to the desktop shell. Inside Tauri it calls the Rust commands; in a plain
// browser (for interface work with `pnpm dev`) it falls back to a small stand-in.

import { parseDocument, isMap, isSeq, type Document } from "yaml";

export type Diagnostic = { severity: "error" | "warning"; code: string; message: string; file: string; line: number; column: number; path: string };
export type OutlineNode = { kind: string; label: string; detail: string; path: string[]; line: number; children: OutlineNode[] };
export type Checked = { name: string | null; diagnostics: Diagnostic[]; outline: OutlineNode[]; scenarios: [string, boolean][] };
export type Opened = { path: string; text: string; checked: Checked };

export type Sample = {
  type: "sample";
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
  protocol?: string | null;
};
export type TickRow = { kind: string; name: string; count: number; errors: number; avgMs: number; maxMs: number };
export type Tick = { type: "tick"; seconds: number; users: number; requests: number; errors: number; rows: TickRow[] };
export type SummaryRow = { kind: string; name: string; count: number; errors: number; avgMs: number; p50Ms: number; p95Ms: number; p99Ms: number; maxMs: number; perSecond: number; reasons: Record<string, number> };
export type Summary = { type: "summary"; seconds: number; requests: number; errors: number; rows: SummaryRow[]; startupMs: number | null };
export type EngineEvent = Sample | Tick | Summary | { type: "flow"; name: string };

export interface Backend {
  initialPath(): Promise<string | null>;
  pickPlan(): Promise<string | null>;
  open(path: string): Promise<Opened>;
  check(path: string, text: string): Promise<Checked>;
  save(path: string, text: string): Promise<void>;
  start(path: string, scenario: string | null, validate: boolean): Promise<void>;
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
  return {
    initialPath: () => invoke("initial_path"),
    pickPlan: async () => {
      const picked = await dialog.open({ multiple: false, filters: [{ name: "Plans", extensions: ["yaml", "yml"] }] });
      return typeof picked === "string" ? picked : null;
    },
    open: (path) => invoke("open_plan", { path }),
    check: (path, text) => invoke("check_text", { path, text }),
    save: (path, text) => invoke("save_plan", { path, text }),
    start: (path, scenario, validate) => invoke("start", { path, scenario, validate, insecure: false }),
    stop: () => invoke("stop"),
    onEvent: (handler) => void listen<EngineEvent>("bt-event", (e) => handler(e.payload)),
    onLog: (handler) => void listen<string>("bt-log", (e) => handler(e.payload)),
    onExit: (handler) => void listen<number | null>("bt-exit", (e) => handler(e.payload)),
  };
}

// ---- Stand-in for a plain browser -------------------------------------------------------

const SAMPLE = `# Example plan (browser preview: nothing is sent anywhere)
version: 2
name: Shop

defaults:
  http:
    baseUrl: \${baseUrl}
    responseTimeout: 60s

profiles:
  local:
    default: true
    variables:
      baseUrl: http://localhost:8080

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
                assert:
                  - status: 200
            - request:
                name: Categories
                path: /api/categories
      - think: 2s
      - request:
          name: Products
          path: /api/products
  checkout:
    name: Purchase
    steps:
      - request:
          name: Pay
          method: POST
          path: /api/checkout
          body:
            json:
              email: anna@example.com

scenarios:
  load:
    workloads:
      - flow: browse
        users: 20
        rampUp: 10s
        duration: 1m
  smoke:
    enabled: false
    workloads:
      - flow: checkout
        users: 1
        iterations: 1
`;

function previewOutline(doc: Document): OutlineNode[] {
  const lines = new LineIndex(doc.toString());
  const steps = (node: unknown, base: string[]): OutlineNode[] => {
    if (!isSeq(node)) return [];
    return node.items.flatMap((item, index) => {
      if (!isMap(item) || item.items.length === 0) return [];
      const pair = item.items[0];
      const kind = String((pair.key as { value?: unknown }).value);
      const value = pair.value as any;
      const path = [...base, String(index), kind];
      const get = (key: string) => (isMap(value) ? value.get(key) : undefined);
      const label = String(get("name") ?? get("path") ?? (typeof value?.value === "string" ? value.value : kind));
      const detail = kind === "request" ? `${get("method") ?? "GET"} ${get("path") ?? get("url") ?? ""}` : "";
      return [{ kind, label, detail, path, line: lines.lineOf((item.range ?? [0])[0]), children: steps(isMap(value) ? value.get("steps", true) : null, [...path, "steps"]) }];
    });
  };
  const out: OutlineNode[] = [];
  const flows = doc.get("flows", true);
  if (isMap(flows)) {
    for (const pair of flows.items) {
      const id = String((pair.key as any).value);
      const flow = pair.value as any;
      out.push({ kind: "flow", label: String(flow?.get?.("name") ?? id), detail: id, path: ["flows", id], line: lines.lineOf(((pair.key as any).range ?? [0])[0]), children: steps(flow?.get?.("steps", true), ["flows", id, "steps"]) });
    }
  }
  const scenarios = doc.get("scenarios", true);
  if (isMap(scenarios)) {
    for (const pair of scenarios.items) {
      const id = String((pair.key as any).value);
      out.push({ kind: "scenario", label: id, detail: "", path: ["scenarios", id], line: lines.lineOf(((pair.key as any).range ?? [0])[0]), children: [] });
    }
  }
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

function previewBackend(): Backend {
  let onEvent: (event: EngineEvent) => void = () => {};
  let onExit: (code: number | null) => void = () => {};
  let timer: ReturnType<typeof setInterval> | undefined;
  const check = (text: string): Checked => {
    const doc = parseDocument(text);
    const lines = new LineIndex(text);
    const diagnostics: Diagnostic[] = doc.errors.map((e) => ({ severity: "error", code: "yaml-syntax", message: e.message.split("\n")[0], file: "preview.yaml", line: lines.lineOf(e.pos[0]), column: 1, path: "" }));
    const scenarios = doc.get("scenarios", true);
    return {
      name: String(doc.get("name") ?? "") || null,
      diagnostics,
      outline: doc.errors.length ? [] : previewOutline(doc),
      scenarios: isMap(scenarios) ? scenarios.items.map((p) => [String((p.key as any).value), (p.value as any)?.get?.("enabled") !== false]) : [],
    };
  };
  const names = ["Homepage content", "Categories", "Products"];
  return {
    initialPath: async () => "preview.yaml",
    pickPlan: async () => "preview.yaml",
    open: async (path) => ({ path, text: SAMPLE, checked: check(SAMPLE) }),
    check: async (_path, text) => check(text),
    save: async () => {},
    start: async (_path, _scenario, validate) => {
      clearInterval(timer);
      if (validate) {
        onEvent({ type: "flow", name: "Browse" });
        names.forEach((name, i) =>
          onEvent({ type: "sample", kind: "request", name, ok: i !== 2, status: i === 2 ? 500 : 200, ms: 3 + i * 4.2, sent: 120, received: 300 + i * 80, transaction: i < 2 ? "Open homepage" : null, error: i === 2 ? "status 500" : null, url: `http://localhost:8080/api/${name.toLowerCase().split(" ")[0]}`, requestHeaders: "GET /api/home HTTP/1.1\r\nhost: localhost:8080\r\naccept: application/json\r\n\r\n", requestBody: i === 2 ? '{"email":"anna@example.com"}' : null, protocol: "HTTP/1.1", responseHeaders: (i === 2 ? "HTTP/1.1 500 Internal Server Error" : "HTTP/1.1 200 OK") + "\r\ncontent-type: application/json\r\ncontent-length: 11\r\n\r\n", responseBody: '{"ok":true}' }),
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
      onExit(null);
    },
    onEvent: (handler) => (onEvent = handler),
    onLog: () => {},
    onExit: (handler) => (onExit = handler),
  };
}

export const backend: Promise<Backend> = inTauri ? tauriBackend() : Promise.resolve(previewBackend());
export const isPreview = !inTauri;
