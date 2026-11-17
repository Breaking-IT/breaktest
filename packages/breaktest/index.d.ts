/// <reference path="./native.d.ts" />
/** Write a message to the engine log from a flow. */
declare const log: Readonly<Pick<Console, "debug" | "info" | "warn" | "error">>;

/** BreakTest authoring API. Runtime capabilities are checked by the installed bt binary. */
declare module "breaktest" {
    import type * as Native from "breaktest/native";
    type DurationPart = `${number}${"ms" | "s" | "m" | "min" | "h"}`;
    /** Runtime validation also accepts longer unit sequences. */
    export type Duration = "0" | DurationPart | `${DurationPart}${DurationPart}`
        | `${DurationPart}${DurationPart}${DurationPart}`
        | `${DurationPart}${DurationPart}${DurationPart}${DurationPart}`;
    /** A pause bound: a `Duration`, or text such as `vu.vars.thinkMin` that holds one; checked
     *  when the pause runs. */
    export type DelayBound = string;
    /** Uses the native per-user seeded random stream, including Gaussian sampling. */
    export type SleepDelay = DelayBound | { fixed: DelayBound }
        | { random: { min: DelayBound; max: DelayBound } }
        | { gaussian: { min: DelayBound; max: DelayBound } };
    export type OnError = "continue" | "stop" | "stopUser" | "stopTest";
    export type Extractor = Native.Extract & { match?: number | "random" | "all" };
    export type Extraction = Readonly<Record<string, Extractor>>;
    /** What an extractor gives: every match as `string[]` with `which: "all"` (or `match: "all"`),
     *  otherwise one text, undefined when nothing matched and there is no default. */
    export type ExtractedValue<X> = X extends { which: "all" } | { match: "all" } ? string[] : string | undefined;
    /** The variables of `vu.vars` that hold every match of an extractor with `which: "all"`, by
     *  name, as `string[]`. Studio declares them from the project's extractors, and `bt
     *  init-types` writes them to `vars.d.ts` (refreshed by `bt check --typecheck`); a project
     *  can declare more:
     *  `declare module "breaktest" { interface ListVars { items: string[] } }`. */
    export interface ListVars {}
    /** The variables of `vu.vars` the project's code makes visible (profile variables, CSV
     *  columns, extracted and assigned names), by name, as text, each with a comment that says
     *  where it comes from. Studio declares them by scanning the project, and `bt init-types`
     *  writes them to `vars.d.ts`; they are what completion offers after `vu.vars.`. A project
     *  can declare more: `declare module "breaktest" { interface KnownVars { token: string } }`. */
    export interface KnownVars {}
    /** `vu.vars`: text by name; the names of `KnownVars` are listed, and the names of `ListVars`
     *  are arrays. */
    export type Vars = Record<string, string> & KnownVars & ListVars;
    export type Check = Native.Assert;
    export interface SampleContext {
        /** Add a failure; never clear an existing one. Valid only during after(). */
        fail(message: string): void;
    }
    export interface Response<E extends Extraction = {}> {
        readonly status: number;
        /** Final verdict after native checks and after(). */
        readonly ok: boolean;
        /** Time to first byte and total received bytes. */
        readonly latency: number;
        readonly size: number;
        /** Native HTTP duration in milliseconds, excluding after(). */
        readonly duration: number;
        /** The values this response's extractors gave, by name: text, or `string[]` for an
         *  extractor with `which: "all"`: its matches in order, `[default]` or `[]` when nothing
         *  matched. */
        readonly extracted: { readonly [K in keyof E]: ExtractedValue<E[K]> };
        header(name: string): string | undefined;
        text(): string;
        /** Type parameter is not runtime schema validation. */
        json<T = unknown>(): T;
        /** Release body bytes and cached body representations early. Idempotent. */
        releaseBody(): void;
    }
    export interface RequestOptions<E extends Extraction = {}> extends Omit<Native.Request, "method" | "url" | "path" | "before" | "after" | "assert" | "extract" | "body" | "response"> {
        name?: string;
        /** A stable identity of this request, unique in the project, optional. It links the request to its recording (`recorded/<id>.json`) and lets tools find it; it never changes what is sent. */
        id?: string;
        /** @deprecated The old name of `id`; still read. When both are given, `id` wins. */
        rec?: string;
        query?: Readonly<Record<string, string>>;
        report?: "always" | "onError" | "never";
        headers?: Readonly<Record<string, string>>;
        json?: unknown;
        body?: Native.Body | Uint8Array;
        extract?: E;
        check?: Check | readonly Check[];
        response?: "discard" | "keep";
        /** undefined instead of void rejects async callbacks in checked TS. */
        after?: (response: Response<E>, sample: SampleContext) => undefined;
    }
    export interface ParallelOptions { concurrency?: number }
    /** A branch of `vu.parallel`: a callback, such as `() => vu.get(…)` or `async () => { … }`,
     *  or a request written directly in the array literal, such as `vu.get(…)`, which the block
     *  starts as it starts a callback. A request made before and passed in has already started:
     *  it is awaited with the block, outside its concurrency limit. */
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
        secret(name: string): string;
        readonly id: number;
        readonly iteration: number;
        readonly state: S;
        /** The user's variables, by name: the profile's variables (and files, flow overrides and
         *  the current row of the profile's CSV files, the next row each iteration), then each value its
         *  requests extract. Typed as text so a value can be sent as it is; a name that was never
         *  set reads as undefined at run time, and a request fails when a header, query value or
         *  path is undefined. An extractor with `which: "all"` stores an array of its matches
         *  (`vu.vars.items[0]`, `vu.vars.items.length`); those names are typed `string[]` through
         *  `ListVars`. Code may assign entries. */
        readonly vars: Vars;
        readonly log: typeof log;
        get<const E extends Extraction = {}>(url: string, options?: RequestOptions<E>): Promise<Response<E>>;
        put<const E extends Extraction = {}>(url: string, options?: RequestOptions<E>): Promise<Response<E>>;
        patch<const E extends Extraction = {}>(url: string, options?: RequestOptions<E>): Promise<Response<E>>;
        delete<const E extends Extraction = {}>(url: string, options?: RequestOptions<E>): Promise<Response<E>>;
        post<const E extends Extraction = {}>(url: string, options?: RequestOptions<E>): Promise<Response<E>>;
        request<const E extends Extraction = {}>(method: string, url: string, options?: RequestOptions<E>): Promise<Response<E>>;
        sleep(duration: SleepDelay): Promise<void>;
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
        profile?: string;
        overrides?: Native.Overrides;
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
    export type Rate = number | `${number}/${"s" | "min" | "h"}`;
    export type Stage = { users: number; rate?: never; rampTo?: never; ramp?: Duration; hold?: Duration }
        | { users?: never; rate?: Rate; rampTo?: Rate; ramp?: Duration; hold?: Duration };
    export type Workload = Omit<Native.Workload, "flow" | "stages"> & {
        flow: Flow;
        stages?: readonly Stage[];
    };
    export type Profile = Native.Profile;
    export interface Project {
        /** Required runtime bindings. Values are supplied separately and never packed. */
        secrets?: readonly string[];
        /** Additional project-relative files needed by dynamic runtime code. */
        assets?: readonly string[];
        name?: string;
        seed?: number;
        profiles?: Readonly<Record<string, Profile>>;
        tests: Readonly<Record<string, {
            duration: Duration;
            profile?: string;
            flows: readonly Workload[];
            setup?: readonly Flow[];
            teardown?: readonly Flow[];
            order?: "together" | "sequence";
        }>>;
    }
    export function defineProject(project: Project): Project;
    export type CsvOptions = Omit<Native.Csv, "file">;
    export interface CsvSource<Row> {
        /** The next row as an object with one text value per column. A row with fewer fields gets `""` for
         *  the missing ones; extra fields are ignored; blank lines are skipped (each reported once per file as a
         *  warning). Declare the columns with `csv<{ id: string; email: string }>(...)` so a misspelt `row.emial`
         *  is a type error; `bt validate` also throws for a column the file lacks, a load run gives `undefined`. */
        next(vu: VU<any>): Readonly<Row>;
    }
    export function csv<Row = Record<string, string>>(path: string, options?: CsvOptions): CsvSource<Row>;
    /** Only inputs explicitly supplied to configuration evaluation are visible. */
    /** A native configuration template for profile/auth fields. In a flow use vu.secret(). */
    export function secret(name: string): string;
    export function env(name: string, fallback?: string): string;
    export class TransportError extends Error { readonly code: string }
    export class ScopeClosedError extends Error {}
    export class BodyUnavailableError extends Error {}
    export class ResponseExpiredError extends Error {}
}
