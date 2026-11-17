// Historical: written when bt had YAML plans; YAML support was removed on 2026-11-17.
// SKETCH: the typings the editor would see for `import ... from "breaktest"`.
// Everything marked [Rust] runs in the engine; JS only holds a handle.

declare module "breaktest" {
    type Duration = `${number}${"ms" | "s" | "m"}`;

    interface Extractor {
        jsonpath?: string;
        regex?: string;
        xpath?: string;
        header?: string;
        match?: number | "random" | "all";
    }

    interface Check {
        status?: number | number[];
        maxDuration?: Duration;
        contains?: string;
        jsonpath?: string;
        equals?: string;
    }

    interface RequestOptions<E extends string = never> {
        /** Sample name in results; defaults to method + path. */
        name?: string;
        headers?: Readonly<Record<string, string>>;
        query?: Readonly<Record<string, string>>;
        json?: unknown;
        body?: string | Uint8Array;
        /** [Rust] Run on the response natively; the body never enters V8. */
        extract?: Record<E, Extractor>;
        /** [Rust] Failed checks mark the sample failed and apply the flow's onError. */
        check?: Check | Check[];
    }

    interface Response<E extends string> {
        readonly status: number;
        readonly duration: number;
        readonly extracted: Readonly<Record<E, string | undefined>>;
        header(name: string): string | undefined;
        /** Copies the body into V8 on first call. */
        text(): string;
        json<T = unknown>(): T;
    }

    interface Http {
        get<E extends string = never>(path: string, options?: RequestOptions<E>): Promise<Response<E>>;
        post<E extends string = never>(path: string, options?: RequestOptions<E>): Promise<Response<E>>;
        put<E extends string = never>(path: string, options?: RequestOptions<E>): Promise<Response<E>>;
        delete<E extends string = never>(path: string, options?: RequestOptions<E>): Promise<Response<E>>;
    }

    /** One virtual user. [Rust] owns its connections, cookies, rng and counters. */
    interface VU {
        readonly id: number;
        readonly iteration: number;
        readonly http: Http;
        /** Think time; skipped during validation runs, like YAML `pause`. */
        sleep(duration: Duration): Promise<void>;
        fail(message: string): void;
        log: Pick<Console, "info" | "warn" | "error" | "debug">;
    }

    interface FlowOptions {
        name: string;
        onError?: "stop" | "continue";
    }

    type Flow = (vu: VU) => Promise<void>;
    export function flow(options: FlowOptions, body: Flow): Flow;

    /** [Rust] Times everything awaited inside as one transaction sample. */
    export function transaction<T>(vu: VU, name: string, body: () => Promise<T>): Promise<T>;

    interface CsvSource<Row> {
        /** [Rust] Next row for this user, per the source's sharing mode. */
        next(vu: VU): Readonly<Row>;
    }
    export function csv<Row = Record<string, string>>(path: string): CsvSource<Row>;
}
