// The editor's side of the language service: promises over messages. The service runs in a Web
// Worker; if one cannot be started it runs on the main thread (ts-main.ts), and `onReset` tells the
// editor to send its files again.
import type { HiddenId } from "./request-ids.ts";
import type { Definition, Completions, Details, Edit, Hover, Problem, Signature } from "./ts-service.ts";
import type { Message, Reply, Request } from "./ts-handler.ts";

export type Transport = {
  post(message: Message): void;
  onmessage: (reply: Reply) => void;
  onerror: (error: unknown) => void;
  terminate(): void;
};

type Pending = { resolve: (value: any) => void; reject: (error: Error) => void };

export class TsClient {
  private transport: Transport | null = null;
  private pending = new Map<number, Pending>();
  private next = 1;
  /** The text the service was last told for each project file that is not being edited. */
  readonly sent = new Map<string, string>();
  readonly stamps = new Map<string, string>();
  /** Called when the service was replaced (the worker failed): everything must be sent again. */
  onReset: () => void = () => {};
  private readonly make: () => Transport;
  private readonly fallback: (() => Transport) | undefined;

  constructor(make: () => Transport, fallback?: () => Transport) {
    this.make = make;
    this.fallback = fallback;
  }

  private connect(): Transport {
    if (this.transport) return this.transport;
    let transport: Transport;
    try { transport = this.make(); } catch (error) { return this.failover(error); }
    return this.attach(transport, true);
  }

  private attach(transport: Transport, mayFallBack: boolean): Transport {
    transport.onmessage = (reply) => {
      const wait = this.pending.get(reply.id);
      if (!wait) return;
      this.pending.delete(reply.id);
      if (reply.error !== undefined) wait.reject(new Error(reply.error)); else wait.resolve(reply.result);
    };
    transport.onerror = (error) => { if (mayFallBack) this.failover(error); };
    this.transport = transport;
    return transport;
  }

  /** The worker could not start or died: use the main thread from now on. */
  private failover(error: unknown): Transport {
    this.transport?.terminate();
    this.transport = null;
    for (const wait of this.pending.values()) wait.reject(new Error(`language service stopped: ${String(error)}`));
    this.pending.clear();
    this.sent.clear();
    this.stamps.clear();
    if (!this.fallback) throw new Error(`language service unavailable: ${String(error)}`);
    const next = this.attach(this.fallback(), false);
    queueMicrotask(() => this.onReset());
    return next;
  }

  request<T>(request: Request): Promise<T> {
    return new Promise<T>((resolve, reject) => {
      let transport: Transport;
      try { transport = this.connect(); } catch (error) { reject(error as Error); return; }
      const id = this.next++;
      this.pending.set(id, { resolve, reject });
      try { transport.post({ ...request, id }); } catch (error) { this.pending.delete(id); reject(error as Error); }
    });
  }

  files(files: Record<string, string>, keep?: string[]) { return this.request<true>({ op: "files", files, keep }); }
  edit(file: string, edits: Edit[]) { return this.request<boolean>({ op: "edit", file, edits }); }
  complete(file: string, pos: number, explicit: boolean, trigger?: string) { return this.request<Completions | null>({ op: "complete", file, pos, explicit, trigger }); }
  details(file: string, pos: number, name: string, source?: string, data?: unknown) { return this.request<Details | null>({ op: "details", file, pos, name, source, data }); }
  ids(file: string) { return this.request<HiddenId[]>({ op: "ids", file }); }
  definition(file: string, pos: number) { return this.request<Definition>({ op: "definition", file, pos }); }
  hover(file: string, pos: number) { return this.request<Hover | null>({ op: "hover", file, pos }); }
  diagnostics(file: string) { return this.request<Problem[]>({ op: "diagnostics", file }); }
  signature(file: string, pos: number, retrigger = false) { return this.request<Signature | null>({ op: "signature", file, pos, retrigger }); }
}

let shared: TsClient | undefined;

/** The one language service of the app, started on first use. */
export function tsClient(): TsClient {
  return shared ??= new TsClient(
    () => {
      const worker = new Worker(new URL("./ts-worker.ts", import.meta.url), { type: "module", name: "bt-typescript" });
      const transport: Transport = {
        post: (message) => worker.postMessage(message),
        onmessage: () => {},
        onerror: () => {},
        terminate: () => worker.terminate(),
      };
      worker.onmessage = (event: MessageEvent<Reply>) => { if (event.data.id !== 0) transport.onmessage(event.data); };
      worker.onerror = (event) => transport.onerror(event.message || "worker error");
      worker.onmessageerror = (event) => transport.onerror(event);
      return transport;
    },
    // Loaded only when needed: the declaration texts are a chunk of their own.
    () => {
      let loaded: Transport | undefined;
      const queue: Message[] = [];
      const transport: Transport = {
        onmessage: () => {},
        onerror: () => {},
        post: (message) => {
          if (loaded) return loaded.post(message);
          queue.push(message);
        },
        terminate: () => loaded?.terminate(),
      };
      void import("./ts-main.ts").then(({ mainThreadTransport }) => {
        loaded = mainThreadTransport();
        loaded.onmessage = (reply) => transport.onmessage(reply);
        for (const message of queue.splice(0)) loaded.post(message);
      });
      return transport;
    },
  );
}
