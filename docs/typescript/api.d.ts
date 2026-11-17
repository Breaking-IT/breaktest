/** Phase-0 contract, not a published or implemented runtime package. */
declare module "breaktest" {
    export type Duration = `${number}${"ms" | "s" | "m" | "h"}`;
    export type OnError = "continue" | "stop" | "stopUser" | "stopTest";
    export interface Extractor {
        jsonpath?: string;
        regex?: string;
        header?: string;
        xpath?: string;
    }
    export type Extraction = Readonly<Record<string, Extractor>>;
    export interface Check {
        status?: number | readonly number[];
        maxDuration?: Duration;
        contains?: string;
    }
    export interface SampleContext {
        /** Add a failure; never clear an existing one. Valid only during after(). */
        fail(message: string): void;
    }
    export interface Response<E extends Extraction = {}> {
        readonly status: number;
        /** Native HTTP duration in milliseconds, excluding after(). */
        readonly duration: number;
        /** `string[]` for an extractor with `which: "all"`; see EXECUTION-CONTRACT.md. */
        readonly extracted: { readonly [K in keyof E]: E[K] extends { which: "all" } | { match: "all" } ? string[] : string | undefined };
        header(name: string): string | undefined;
        text(): string;
        /** Type parameter is not runtime schema validation. */
        json<T = unknown>(): T;
        /** Release body bytes and cached body representations early. Idempotent. */
        releaseBody(): void;
    }
    export interface RequestOptions<E extends Extraction = {}> {
        name?: string;
        headers?: Readonly<Record<string, string>>;
        json?: unknown;
        body?: string | Uint8Array;
        extract?: E;
        check?: Check | readonly Check[];
        response?: "discard" | "keep";
        /** undefined instead of void rejects async callbacks in checked TS. */
        after?: (response: Response<E>, sample: SampleContext) => undefined;
    }
    export interface ParallelOptions { concurrency?: number }
    /** A callback, or a request written directly in the array literal (see the contract). */
    export type Branch = (() => unknown) | Promise<Response<{}>>;
    export type BranchResults<T extends readonly Branch[]> = {
        -readonly [K in keyof T]: T[K] extends () => infer R ? Awaited<R> : Awaited<T[K]>;
    };
    export interface RetryOptions {
        times: number;
        wait?: Duration;
        backoff?: number;
        report?: "all" | "last";
    }
    export type RetryResult<T> =
        | { readonly ok: true; readonly value: T }
        | { readonly ok: false; readonly error: Error };
    export interface BackgroundOptions {
        /** Stable within a flow; reaching the same key applies ifRunning. */
        key: string;
        onIterationEnd?: "stop" | "cancel" | "wait" | "keep";
        ifRunning?: "skip" | "restart" | "wait";
        onError?: "continue" | "stop" | "endIteration" | "endIterationNow";
        onTestEnd?: "stop" | "cancel";
    }
    export interface BackgroundHandle {
        stop(mode?: "drain" | "cancel"): Promise<void>;
        join(): Promise<void>;
    }
    export interface VU<S extends object = Record<string, unknown>> {
        readonly id: number;
        readonly iteration: number;
        readonly state: S;
        readonly log: Pick<Console, "debug" | "info" | "warn" | "error">;
        get<const E extends Extraction = {}>(url: string, options?: RequestOptions<E>): Promise<Response<E>>;
        post<const E extends Extraction = {}>(url: string, options?: RequestOptions<E>): Promise<Response<E>>;
        request<const E extends Extraction = {}>(method: string, url: string, options?: RequestOptions<E>): Promise<Response<E>>;
        sleep(duration: Duration): Promise<void>;
        transaction<T>(name: string, body: () => Promise<T>): Promise<T>;
        parallel<const T extends readonly Branch[]>(branches: T, options?: ParallelOptions): Promise<BranchResults<T>>;
        retry<T>(options: RetryOptions, body: () => Promise<T>): Promise<RetryResult<T>>;
        /** Starts registered background work; does not await its completion. */
        background(options: BackgroundOptions, body: (vu: VU<S>) => Promise<void>): Promise<BackgroundHandle>;
        stop(scope: "iteration" | "user" | "test"): never;
    }
    export interface FlowOptions<S extends object> {
        name: string;
        onError?: OnError;
        /** New mutable state object per user; no shared module object may be returned. */
        state?: () => S;
        setup?: (vu: VU<S>) => Promise<void>;
        teardown?: (vu: VU<S>) => Promise<void>;
    }
    const flowBrand: unique symbol;
    export interface Flow { readonly [flowBrand]: true }
    export function flow<S extends object = Record<string, unknown>>(
        options: FlowOptions<S>, body: (vu: VU<S>) => Promise<void>,
    ): Flow;
    export interface Stage { users: number; ramp?: Duration; hold?: Duration }
    export interface Profile {
        http: { baseUrl: string; responseTimeout?: Duration };
        headers?: Readonly<Record<string, string>>;
    }
    export interface Project {
        profiles: Readonly<Record<string, Profile>>;
        tests: Readonly<Record<string, {
            duration: Duration;
            profile?: string;
            flows: readonly { flow: Flow; stages: readonly Stage[]; pacing?: Duration }[];
        }>>;
    }
    export function defineProject(project: Project): Project;
    export class TransportError extends Error { readonly code: string }
    export class ScopeClosedError extends Error {}
    export class BodyUnavailableError extends Error {}
    export class ResponseExpiredError extends Error {}
}
