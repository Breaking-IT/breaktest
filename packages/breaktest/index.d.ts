/// <reference path="./native.d.ts" />
/// <reference path="./playwright.d.ts" />
/// <reference path="./expect.d.ts" />
/** Write a message to the engine log from a flow. */
declare const logs: Readonly<Pick<Console, "debug" | "info" | "warn" | "error">>;
declare const log: typeof logs;

/** Stop the flow with an error. The importers write `fail("script not translated yet")` where
 *  they could not translate a script. */
declare function fail(message: unknown): never;

/** Values shared by every virtual user of the run, as text by name. Set or remove a value in
 *  one place (for example a setup flow) and read it in another.
 * @example shared.set("token", "abc"); shared.get("token"); */
declare const shared: import("breaktest").Shared;

/** Read data files of the project, relative to the project folder. */
declare const files: import("breaktest").Files;

/** The cookie jar of the running user; the same jar as `vu.cookies`. */
declare const cookies: import("breaktest").CookieJar;

/** Parse XML and query it with XPath. */
declare const xml: import("breaktest").Xml;

/** Hex, base64 or raw bytes of a message digest; `encoding` defaults to `"hex"`.
 *  `algorithm` is MD5, SHA-1, SHA-256, SHA-384 or SHA-512 (case and hyphens do not matter).
 * @example hash("SHA-256", "abc") */
declare function hash(algorithm: string, data: string | Uint8Array | ArrayBuffer, encoding?: "hex" | "base64"): string;
/** The raw bytes of a message digest. */
declare function hash(algorithm: string, data: string | Uint8Array | ArrayBuffer, encoding: "bytes"): Uint8Array;

/** Keyed digest (HMAC) of `data`. `algorithm` is as for `hash`, with or without an `Hmac`
 *  prefix (`"HmacSHA256"`); `encoding` defaults to `"hex"`.
 * @example hmac("HmacSHA256", secret, payload, "base64") */
declare function hmac(algorithm: string, key: string | Uint8Array | ArrayBuffer, data: string | Uint8Array | ArrayBuffer, encoding?: "hex" | "base64"): string;
/** The raw bytes of a keyed digest (HMAC) of `data`. */
declare function hmac(algorithm: string, key: string | Uint8Array | ArrayBuffer, data: string | Uint8Array | ArrayBuffer, encoding: "bytes"): Uint8Array;

/** Format a date (or Unix milliseconds; now when omitted) in Java pattern letters and the
 *  machine's time zone.
 * @example format(new Date(), "yyyy-MM-dd HH:mm:ss.SSS") */
declare function format(date: Date | number | undefined, pattern: string): string;
/** Shift the supplied local date or the current time by an ISO duration (`P1Y2M`, `P3D`,
 *  `PT-2H`); years and months move the calendar, a day past a month's end becomes its last day.
 *  An empty pattern gives Unix milliseconds. */
declare function timeShift(pattern: string, amount: string, base?: string): string;

/** Parse text written in Java pattern letters (machine's time zone unless the pattern has an
 *  offset). Throws when the text does not match.
 * @example parseDate("2024-02-29", "yyyy-MM-dd") */
declare function parseDate(value: string, pattern: string): Date;

/** The variables of the running user, as `vu.vars`. Kept for projects written by earlier
 *  importers; new code reads and assigns `vu.vars`. */
declare const vars: {
    /** The value, or undefined when the variable is not set. */
    get(name: string): string | undefined;
    /** Set a variable; `null` or `undefined` removes it. */
    put(name: string, value: unknown): void;
    /** Same as `put`. */
    set(name: string, value: unknown): void;
    /** Whether the variable is set. */
    has(name: string): boolean;
    /** Remove the variable. */
    remove(name: string): void;
};

/** BreakTest authoring API. Runtime capabilities are checked by the installed bt binary. */
declare module "breaktest" {
    import type * as Native from "breaktest/native";
    type ComparisonKey = "lt" | "lte" | "gt" | "gte" | "eq" | "neq";
    type Comparison = {
        [K in ComparisonKey]: Record<K, number> & Partial<Record<Exclude<ComparisonKey, K> | "limit" | "condition", never>>
    }[ComparisonKey];
    /** An end-of-run rule, for example { scope: "request", metric: "peakRpm", gte: 1200 }. */
    export type Threshold = (Omit<Native.Threshold, "condition" | "limit"> & Comparison)
        | (Native.Threshold & Partial<Record<ComparisonKey, never>>);
    type DurationPart = `${number}${"ms" | "s" | "m" | "min" | "h"}`;
    /** Runtime validation also accepts longer unit sequences. */
    export type Duration = "0" | DurationPart | `${DurationPart}${DurationPart}`
        | `${DurationPart}${DurationPart}${DurationPart}`
        | `${DurationPart}${DurationPart}${DurationPart}${DurationPart}`;
    /** A pause bound: a `Duration`, or text such as `vu.vars.thinkMin` that holds one; checked
     *  when the pause runs. */
    export type DelayBound = string;
    interface DelayRange {
        /** Shortest allowed pause. */
        min: DelayBound;
        /** Longest allowed pause. */
        max: DelayBound;
    }
    /** Uses the native per-user seeded random stream, including Gaussian sampling. */
    export type SleepDelay = DelayBound | {
        /** Pause for exactly this duration. */
        fixed: DelayBound;
    } | {
        /** Sample uniformly between the bounds. */
        random: DelayRange;
    } | {
        /** Sample a Gaussian pause within the bounds. */
        gaussian: DelayRange;
    };
    export interface SampleOptions {
        /** Group metrics by these sample tags. More specific tags override inherited values. */
        tags?: Record<string, string>;
        /** Per-sample fields such as trace identifiers. Excluded from metric grouping and reports. */
        metadata?: Record<string, string>;
        /** Completion time as a Date or whole Unix milliseconds. Defaults to now. */
        timestamp?: Date | number;
        /** Optional HTTP-style status code from 100 to 599. */
        status?: number;
        /** Failure reason for summaries and stored error details. */
        error?: string;
        /** Latency in milliseconds. Defaults to zero. */
        latencyMs?: number;
        /** Connection time in milliseconds. Omit if no connection was measured. */
        connectMs?: number;
        /** Number of bytes sent. Defaults to zero. */
        sentBytes?: number;
        /** Number of bytes received. Defaults to zero. */
        receivedBytes?: number;
    }
    export type OnError = "continue" | "stop" | "stopUser" | "stopTest";
    export type Extractor = Native.Extract & {
        /** Alias for which. Select a one-based match, a random match, or all matches. */
        match?: number | "random" | "all";
    };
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
    /** `shared`: text values visible to every virtual user. */
    export interface Shared {
        /** The value, or undefined when none is set. */
        get(name: string): string | undefined;
        /** Store a value; `null` or `undefined` removes it. */
        set(name: string, value: string | number | boolean | null | undefined): void;
        /** Remove the value. */
        remove(name: string): void;
    }
    /** `files`: text files relative to the project folder; they can also be written by `append`. */
    export interface Files {
        /** The whole file. Throws when it cannot be read. */
        read(path: string): string;
        /** The lines of the file, without line terminators or a final empty line. */
        lines(path: string): string[];
        /** Add text to the end of the file, creating it if needed. */
        append(path: string, data: string): void;
    }
    export interface CookieInit {
        /** The cookie name. */
        name: string;
        /** The cookie value. */
        value: string;
        /** Required, for example "example.com". */
        domain: string;
        /** Defaults to "/". */
        path?: string;
        /** Send it only over HTTPS. Defaults to false. */
        secure?: boolean;
    }
    /** The cookies of one virtual user. */
    export interface CookieJar {
        /** The value of the cookie that would be sent to `url`, or undefined. Without `url`, the first
         *  cookie with this name. */
        get(name: string, url?: string): string | undefined;
        /** Add a cookie, or replace the one with the same name, domain and path. */
        set(cookie: CookieInit): void;
        /** Remove the cookie with this name, domain and path (default "/"). */
        delete(cookie: Pick<CookieInit, "name" | "domain" | "path">): void;
        /** Remove every cookie. */
        clear(): void;
    }
    /** A user's credentials by URL prefix (JMeter's HTTP Authorization Manager). Requests under
     *  a registered `url` use them; a request's own `auth` comes first, the profile's last. */
    export interface AuthRegistry {
        /** Register, or replace, the credentials for `rule.url`. Values are read now.
         * @example vu.auth.add({ url: "https://sso.example.com/", username: vu.vars.user, password: vu.vars.password, mechanism: "ntlm" });
         */
        add(rule: Native.Auth): void;
        /** Forget those of `url`; false when there were none. */
        remove(url: string): boolean;
        /** Forget all. */
        clear(): void;
    }
    /** A node of an XML document, or a document. */
    export interface XmlNode {
        /** The text content. */
        readonly text: string;
        /** The markup of this node. */
        readonly xml: string;
        /** Nodes matching an XPath expression, relative to this node. */
        find(path: string): XmlNode[];
        /** The first match of `find`, or undefined. */
        first(path: string): XmlNode | undefined;
        /** An attribute of this node's element, or undefined. */
        attr(name: string): string | undefined;
        /** The markup, as `xml`. */
        toString(): string;
    }
    export interface Xml {
        /** Parse a document. Throws when it is not well-formed. */
        parse(source: string): XmlNode;
    }
    /** The request's sample, as `after` sees it: it can fail the sample and set the times and
     *  status it is recorded with (as JMeter's `SampleResult.setElapsed`, `setLatency` and
     *  `setResponseCode` do). Every method is valid only while after() runs; later calls throw.
     *
     *  What is set is what is recorded: the request's sample, the validation event, the results
     *  store and the thresholds all use it. The validation event's `responseStats.measured`
     *  keeps the measured values that were replaced.
     *  - The checks of `check` and the default status check run before after(), on the measured
     *    values: setting a status does not pass or fail the sample. Call fail() for that.
     *  - `response.duration`, `latency` and `status` read the measured values while after()
     *    runs, and the values set once it has returned.
     *  - A transaction with `timing: "sumSamples"` adds up the times set. Any other transaction
     *    measures its own wall-clock time, which the times set do not change.
     *  - Times are milliseconds and may have a fraction. They are stored at the run's precision,
     *    as a measured time is: whole milliseconds by default (half a millisecond rounds up),
     *    or microseconds with `metricsPrecision: "microseconds"`.
     *  @example after(response, sample) {
     *      // The server's own timing, without the queue in front of it.
     *      sample.setDuration(Number(response.header("x-processing-ms")));
     *  }
     */
    export interface SampleContext {
        /** Add a failure; never clear an existing one. */
        fail(message: string): void;
        /** Record the sample with this response time, in milliseconds (0 or more), in place of
         *  the measured one. A latency longer than it is lowered to it. */
        setDuration(ms: number): void;
        /** Record the sample with this latency (time to first byte), in milliseconds (0 or
         *  more), in place of the measured one. It never exceeds the sample's response time. */
        setLatency(ms: number): void;
        /** Record the sample with this status code (100–599) in place of the received one. The
         *  sample's verdict does not change. */
        setStatus(code: number): void;
    }
    export interface Response<E extends Extraction = {}> {
        /** HTTP status code or UDP sampler status. */
        readonly status: number;
        /** Final verdict after native checks and after(). */
        readonly ok: boolean;
        /** Time to first byte for HTTP or elapsed sampler time for UDP, in milliseconds. */
        readonly latency: number;
        /** Number of response bytes received. */
        readonly size: number;
        /** Native sampler duration in milliseconds, excluding after(). */
        readonly duration: number;
        /** The values this response's extractors gave, by name: text, or `string[]` for an
         *  extractor with `which: "all"`: its matches in order, `[default]` or `[]` when nothing
         *  matched. */
        readonly extracted: { readonly [K in keyof E]: ExtractedValue<E[K]> };
        /** Read a response header by name. Missing headers return undefined. */
        header(name: string): string | undefined;
        /** Read the retained response body as text. */
        text(): string;
        /** Copy the retained response body as raw bytes. */
        bytes(): Uint8Array;
        /** Consume the retained body and return its bytes. Further body reads fail.
         * UDP transfers the datagram storage to the returned array. */
        takeBytes(): Uint8Array;
        /** Parse the retained body as JSON. The type parameter describes the expected shape. */
        json<T = unknown>(): T;
        /** Release body bytes and cached body representations early. Idempotent. */
        releaseBody(): void;
    }
    export interface HttpResponse<E extends Extraction = {}> extends Response<E> {
        /** The prepared request for the final HTTP exchange, after redirects. */
        readonly request: {
            /** The HTTP method that was sent. */
            readonly method: string;
            /** The absolute URL that was sent. */
            readonly url: string;
            /** Read a sent request header by name. Missing headers return undefined. */
            header(name: string): string | undefined;
            /** The sent request body as text. */
            text(): string;
            /** Copy the sent request body as raw bytes. */
            bytes(): Uint8Array;
        };
    }
    export interface RequestOptions<E extends Extraction = {}> extends Omit<Native.Request, "method" | "url" | "path" | "before" | "after" | "assert" | "extract" | "body"> {
        /** Group metrics by these request tags. More specific tags override inherited values. */
        tags?: Record<string, string>;
        /** Per-sample fields such as trace identifiers. Excluded from metric grouping and reports. */
        metadata?: Record<string, string>;
        /** Label in request results. Defaults to the request path without the query. */
        name?: string;
        /** A stable identity of this request, unique in the project, optional. It links the request to its recording (`recorded/<id>.json`) and lets tools find it; it never changes what is sent. */
        id?: string;
        /** Append query parameters. An undefined value fails the request. */
        query?: Readonly<Record<string, string>>;
        /** Choose which request samples to record. Defaults to "always". */
        report?: "always" | "onError" | "never";
        /** Send these HTTP headers. An undefined value fails the request. */
        headers?: Readonly<Record<string, string>>;
        /** Serialize the value as a JSON request body. */
        json?: unknown;
        /** Send text, bytes, form data, a file or multipart content. */
        body?: Native.Body | Uint8Array;
        /** Store response matches in vu.vars and response.extracted before the request resolves.
         * @example extract: { token: { jsonpath: "$.token" } }
         */
        extract?: E & Extraction;
        /** Apply every supplied check. A status check replaces the default failure on 4xx or 5xx.
         * @example check: [{ status: 200 }, { contains: "ok" }]
         */
        check?: Check | readonly Check[];
        /** Runs synchronously after extraction and checks. Call sample.fail(message) to fail this
         *  response, and sample.setDuration, setLatency or setStatus to record it with other
         *  values (see `SampleContext`). */
        after?: (response: HttpResponse<E>, sample: SampleContext) => undefined;
    }
    /** Match a complete incoming message by its text or binary content. */
    export type WsMatch = string | Uint8Array | {
        /** Match the entire text message. */
        exact: string;
    } | {
        /** Search a text message with a Rust regular expression. */
        regex: string;
    };
    export type SseMatch = string | {
        /** Exact event type, defaulting to "message" on an unnamed event. */
        eventName?: string;
        /** Exact EventSource ID, inherited until the stream changes it. */
        eventId?: string;
        /** Substring of the assembled event data. */
        contains?: string;
        /** Exact event data. */
        exact?: string;
        /** Rust regular expression applied to the event data. */
        regex?: string;
    };
    export interface SseConnectOptions<S extends object = Record<string, unknown>> extends WsOptions {
        /** Run a callback on each matching event for the life of this stream. */
        on?: readonly SocketMatchHandler<S, SseMatch, SseResponse>[];
        /** Absolute HTTP or HTTPS event-stream URL. */
        url: string;
        /** HTTP method, defaults to GET. */
        method?: string;
        /** UTF-8 text or raw HTTP request bytes. */
        body?: string | ArrayBuffer | ArrayBufferView;
        /** Additional request headers. */
        headers?: Readonly<Record<string,string>>;
        /** Policy for an existing stream with this ID. Defaults to reconnect. */
        existingSessionAction?: "reconnect" | "reuse" | "fail";
        /** Independent queues populated from the instant the stream opens. */
        listeners?: Readonly<Record<string,SseMatch>>;
        /** Record a separate message count for each event, outside request totals. Defaults to true. */
        countIncoming?: boolean;
        /** Group all incoming event metrics under this name. */
        incomingSampleName?: string;
        /** Maximum size of an event during parsing. Defaults to one MiB. */
        maxEventBytes?: number;
        /** Recording containing this stream's handshake and event trail. */
        id?: string;
    }
    export interface SseReceiveOptions extends WsOptions {
        /** Match data, event type, or ID before consuming an event. */
        match?: SseMatch;
        /** Receive from this named listener. */
        listener?: string;
        /** Record a timeout as a failure. Defaults to true. */
        failOnTimeout?: boolean;
    }
    export interface SseResponse extends Response {
        /** Metadata for a consumed event. */
        readonly extracted: {
            /** Effective event name. */
            readonly eventName?: string;
            /** Last event ID, including an empty ID. */
            readonly eventId?: string;
        };
    }
    export interface WsOptions {
        /** Connection identifier within this virtual user. */
        socketId: string;
        /** Name in sample results. */
        name?: string;
        /** Maximum operation duration, default 10 seconds. */
        timeout?: Duration;
    }
    export interface SocketMatchHandler<S extends object, M, R extends Response> {
        /** Label in the Studio outline. */
        name?: string;
        /** Select incoming text or binary messages. */
        match: M;
        /** Run for each matching message with the same VU state and a separate flow scope. */
        handle: (vu: VU<S>, message: R) => void | Promise<void>;
    }
    export type WsMatchHandler<S extends object = Record<string, unknown>> = SocketMatchHandler<S, WsMatch, Response>;
    export interface WsConnectOptions<S extends object = Record<string, unknown>> extends WsOptions {
        /** Absolute ws:// or wss:// URL. */
        url: string;
        /** Reconnect (default), reuse an open socket (status 200, its handlers stay), or fail when the ID is in use. */
        existingSessionAction?: "reconnect" | "reuse" | "fail";
        /** Offer permessage-deflate when negotiating the connection. */
        compression?: boolean;
        /** Additional HTTP upgrade headers. */
        headers?: Readonly<Record<string,string>>;
        /** Record a separate message count for every incoming data message, outside request totals. Defaults to true. */
        countIncoming?: boolean;
        /** Name of incoming samples. Defaults to the connect name followed by " / message". */
        incomingSampleName?: string;
        /** Run handlers on matching messages for the life of this connection. */
        on?: readonly WsMatchHandler<S>[];
        /** Link to the recorded handshake and message trail. */
        id?: string;
    }
    export interface WsSendOptions extends WsOptions {
        /** Text or binary message to send. */
        payload: UdpData;
        /** Wait for a reply. Defaults to true when a matcher is supplied. */
        waitForResponse?: boolean;
        /** Incoming data that completes this send. */
        match?: WsMatch;
    }
    export interface WsReceiveOptions extends WsOptions {
        /** Consume the first data message satisfying this matcher. */
        match?: WsMatch;
    }
    export type UdpData = string | ArrayBuffer | ArrayBufferView;
    export interface UdpBindOptions {
        /** Unused socket ID within this VU. */
        socketId: string;
        /** Local IP address. Defaults to 0.0.0.0. Use :: for IPv6. */
        bindAddress?: string;
        /** Local port. Omit or pass zero for OS allocation. */
        bindPort?: number;
        /** Inclusive range of allowed ports. Requires bindPort omitted or zero. */
        portRange?: readonly [number, number];
    }
    export interface UdpBinding {
        /** Bound IP address, which may be a wildcard. */
        localAddress: string;
        /** Actual port held until the socket closes. */
        localPort: number;
    }
    interface UdpOptions {
        /** Record the request sample always (default), only on failure, or never. */
        report?: "always" | "onError" | "never";
        /** Keep the matched datagram (default) or discard its body after matching and counting it. */
        response?: "keep" | "discard";
        /** Label used for this request sample. */
        name?: string;
        /** Time limit for the whole operation, including the wait for a socket in use. Defaults to 60s. */
        timeout?: Duration;
        /** Accept the first datagram containing this contiguous byte sequence. */
        match?: UdpData;
        /** Close the socket when the operation finishes, including on timeout. */
        closeSocket?: boolean;
    }
    export type UdpSendOptions<S extends object = Record<string, unknown>> = UdpOptions & ({
        /** Register persistent datagram handlers before sending on a named socket. */
        on: readonly SocketMatchHandler<S, WsMatch, Response>[];
        /** Named socket that owns these handlers. */
        socketId: string;
        /** Keep the socket open for incoming datagrams. */
        closeSocket?: false;
    } | {
        /** Omit handlers for a regular UDP send. */
        on?: undefined;
    }) & {
        /** Unread datagrams to keep for udpReceive on a named socket (1–64).
         * Defaults to 1, or 64 with on handlers. Drops the oldest on overflow.
         * Set when opening the socket. Later sends may omit it or repeat the same value. */
        receiveBufferSize?: number;
        /** One datagram, including a possible empty payload. */
        payload: UdpData;
        /** Receive a reply after sending. Defaults to true. */
        waitForResponse?: boolean;
        /** Local IPv4 or IPv6 address. Defaults to a wildcard of the peer's family. */
        bindAddress?: string;
        /** Local UDP port. Defaults to an ephemeral port. */
        bindPort?: number;
    } & ({
        /** Remote hostname or IP address. */
        host: string;
        /** Destination port, from 1 to 65535. */
        port: number;
        /** Keep the connected socket under this ID for the lifetime of this VU. */
        socketId?: string;
    } | {
        /** Reuse a socket previously opened by this VU. */
        socketId: string;
        /** Supply both host and port when opening a socket. */
        host?: never;
        /** Supply both host and port when opening a socket. */
        port?: never;
    });
    export interface UdpReceiveOptions extends UdpOptions {
        /** ID of a socket opened by this VU. */
        socketId: string;
        /** Record a failed sample on timeout. Defaults to false (successful no-content sample). */
        failOnTimeout?: boolean;
    }
    /** Which browser requests' errors are expected. A URL alone allows every request error at the URLs it matches. */
    export type BrowserErrorRule = {
        /** An absolute HTTP(S) URL without `*` matches that URL exactly, query included. Anything
         * else is a URL pattern, as in `browser.block`: a host (`cdn.example.com` with its
         * subdomains, `*.example.com` only them, optionally `:port`), or a glob over the whole URL
         * where `*` matches within a path segment and `**` across segments
         * (`api.example.com/v1/**`, `https://example.com/auth/*`, `**` + `/collect?**`).
         * @example "api.example.com/v1/**" */
        url: string;
        /** Limit the rule to this HTTP method. Omit to match any method. */
        method?: string;
    } & ({
        /** Expected HTTP error status, from 400 to 599. */
        status: number;
        /** HTTP status rules match responses. */
        networkError?: never;
    } | {
        /** Network errors have no HTTP status. */
        status?: never;
        /** Exact Chromium network error. Omit to allow every request error for the URL. */
        networkError?: string;
    });
    export interface TransactionOptions {
        /** Tags on this transaction and its children. */
        tags?: Record<string, string>;
        /** Measure elapsed wall time (default), add child sample durations, or subtract merged timer pauses from wall time. */
        timing?: "elapsed" | "sumSamples" | "excludeTimers";
    }

    export interface ParallelOptions {
        /** Maximum branches started by this block at once. Defaults to starting all branches. */
        concurrency?: number;
    }
    /** A branch of `vu.parallel`: a callback, such as `() => vu.get(…)` or `async () => { … }`,
     *  or a request written directly in the array literal, such as `vu.get(…)`, which the block
     *  starts as it starts a callback. A request made before and passed in has already started:
     *  it is awaited with the block, outside its concurrency limit. */
    export type Branch = (() => unknown) | Promise<Response<{}>>;
    export type BranchResults<T extends readonly Branch[]> = {
        -readonly [K in keyof T]: T[K] extends () => infer R ? Awaited<R> : Awaited<T[K]>;
    };
    export interface RetryOptions {
        /** Number of additional attempts after the first failure. */
        times: number;
        /** Pause before retrying. Defaults to zero. */
        wait?: Duration;
        /** Multiply the wait after each attempt. Defaults to 1. */
        backoff?: number;
        /** Record all attempts (default) or only the final attempt. */
        report?: "all" | "last";
    }
    export type RetryResult<T> =
        | {
            /** The callback succeeded. */
            readonly ok: true;
            /** Value returned by the successful attempt. */
            readonly value: T;
        }
        | {
            /** All attempts failed. */
            readonly ok: false;
            /** Failure from the final attempt. */
            readonly error: Error;
        };
    export interface BackgroundOptions {
        /** Stable within a flow; reaching the same key applies ifRunning. */
        key: string;
        /** Choose how background work ends with its iteration. Defaults to "stop", draining the current request. */
        onIterationEnd?: "stop" | "cancel" | "wait" | "keep";
        /** Action when the key already has running work. Defaults to "skip". */
        ifRunning?: "skip" | "restart" | "wait";
        /** Handle a failure in the background branch. Defaults to "continue". */
        onError?: "continue" | "stop" | "endIteration" | "endIterationNow";
        /** Drain or cancel background work at test end. Defaults to "stop". */
        onTestEnd?: "stop" | "cancel";
    }
    export interface BackgroundHandle {
        /** Stop the background branch, draining in-flight work or cancelling it.
         * @example await refresh.stop("drain");
         */
        stop(mode?: "drain" | "cancel"): Promise<void>;
        /** Wait for this background branch to finish. */
        join(): Promise<void>;
    }
    export interface VU<S extends object = Record<string, unknown>> {
        /** Read a declared runtime secret supplied to this run. */
        secret(name: string): string;
        /** Identifier of this virtual user, from 1. With `newUserEachIteration` (the default)
         *  each iteration is a new user with a new id; `vu.slot` stays. */
        readonly id: number;
        /** This user's iteration, from 0: always 0 with `newUserEachIteration`. */
        readonly iteration: number;
        /** This user's slot in its workload, from 1, like JMeter's `__threadNum`: kept across new
         *  users, the lowest free number, never shared by slots running at the same time. Slot 1
         *  in the test's setup and teardown flows and in validation. */
        readonly slot: number;
        /** Iterations run under this slot number before this one, from 0, like k6's `__ITER`. */
        readonly slotIteration: number;
        /** When the run started, in epoch ms; the same for every user. */
        readonly testStartedAt: number;
        /** When this user was made, in epoch ms. */
        readonly userStartedAt: number;
        /** When this user's setup or current iteration began, in epoch ms. */
        readonly iterationStartedAt: number;
        /** The name of the flow this user runs. */
        readonly flow: string;
        /** This user's flow entry name in the test, else the flow's name. */
        readonly workload: string;
        /** Mutable state shared across this user’s iterations. */
        readonly state: S;
        /** The user's variables, by name: the profile's variables (and files, flow overrides and
         *  the current row of the profile's CSV files, the next row each iteration), then each value its
         *  requests extract. Typed as text so a value can be sent as it is; a name that was never
         *  set reads as undefined at run time, and a request fails when a header, query value or
         *  path is undefined. An extractor with `which: "all"` stores an array of its matches
         *  (`vu.vars.items[0]`, `vu.vars.items.length`); those names are typed `string[]` through
         *  `ListVars`. Code may assign entries. */
        readonly vars: Vars;
        /** Write a message from this virtual user. */
        readonly log: typeof log;
        /** Fresh traceparent span per call. The same group shares a trace ID for this user's
         *  iteration. Optionally include a matching legacy request-id. */
        traceHeaders(group: string, legacyRequestId?: boolean): Record<string, string>;
        /** Send an HTTP GET request. A relative path uses the profile’s baseUrl.
         * @example await vu.get("/products/42", { name: "Product details", check: { status: 200 } });
         */
        get<const E extends Extraction = {}>(url: string, options?: RequestOptions<E>): Promise<HttpResponse<E>>;
        /** Send an HTTP PUT request. A relative path uses the profile’s baseUrl.
         * @example await vu.put("/cart/42", { json: { quantity: 2 } });
         */
        put<const E extends Extraction = {}>(url: string, options?: RequestOptions<E>): Promise<HttpResponse<E>>;
        /** Send an HTTP PATCH request. A relative path uses the profile’s baseUrl.
         * @example await vu.patch("/profile", { json: { city: "Amsterdam" } });
         */
        patch<const E extends Extraction = {}>(url: string, options?: RequestOptions<E>): Promise<HttpResponse<E>>;
        /** Send an HTTP DELETE request. A relative path uses the profile’s baseUrl.
         * @example await vu.delete("/cart/42");
         */
        delete<const E extends Extraction = {}>(url: string, options?: RequestOptions<E>): Promise<HttpResponse<E>>;
        /** Send an HTTP HEAD request. A relative path uses the profile’s baseUrl.
         * @example await vu.head("/health");
         */
        head<const E extends Extraction = {}>(url: string, options?: RequestOptions<E>): Promise<HttpResponse<E>>;
        /** The cookies of this virtual user; the same jar as the global `cookies`. */
        readonly cookies: CookieJar;
        /** This user's credentials by URL prefix. */
        readonly auth: AuthRegistry;
        /** Send an HTTP POST request. A relative path uses the profile’s baseUrl.
         * @example await vu.post("/cart", { json: { productId: 42, quantity: 1 } });
         */
        post<const E extends Extraction = {}>(url: string, options?: RequestOptions<E>): Promise<HttpResponse<E>>;
        /** Send an HTTP request with an explicit method. Relative paths use the active profile’s baseUrl.
         * @example await vu.request("HEAD", "/health");
         */
        request<const E extends Extraction = {}>(method: string, url: string, options?: RequestOptions<E>): Promise<HttpResponse<E>>;
        /** Open an SSE session and return once its response headers arrive. */
        sseConnect(options: SseConnectOptions<S>): Promise<Response>;
        /** Receive a queued or future matching event from this stream. */
        sseReceive(options: SseReceiveOptions): Promise<SseResponse>;
        /** Close the named stream and cancel pending receivers. */
        sseClose(options: WsOptions): Promise<Response>;
        /** Open a named WebSocket owned by this virtual user. */
        wsConnect(options: WsConnectOptions<S>): Promise<Response>;
        /** Send text or binary data and optionally wait for a matching reply. */
        wsSend(options: WsSendOptions): Promise<Response>;
        /** Consume a queued or future matching message from this socket. */
        wsReceive(options: WsReceiveOptions): Promise<Response>;
        /** Complete the close handshake and release this socket ID. */
        wsClose(options: WsOptions): Promise<Response>;
        /** Reserve a local socket before sending. Supply host and port on the first udpSend. */
        udpBind(options: UdpBindOptions): Promise<UdpBinding>;
        /** Release an idle named socket, even before its first send. Safe to repeat. */
        udpClose(options: {
            /** ID of the UDP socket to release for this VU. */
            socketId: string;
        }): Promise<void>;
        /** Send one UDP datagram and optionally wait for a matching response. */
        udpSend(options: UdpSendOptions<S>): Promise<Response>;
        /** Check buffered datagrams in arrival order, then wait for the first match.
         * Discards nonmatches and consumes the matching datagram once. */
        udpReceive(options: UdpReceiveOptions): Promise<Response>;
        /** Record a response time in milliseconds under the current transaction, if any.
         * Millisecond precision rounds elapsed time to the nearest millisecond, with ties rounded up. Completion time defaults to now.
         * Success defaults to true, regardless of the supplied status or error. */
        sample(name: string, responseTimeMs: number, successful?: boolean, options?: SampleOptions): void;
        /** Omit the success flag to record a successful sample with options or a completion time. */
        sample(name: string, responseTimeMs: number, timestampOrOptions?: Date | number | SampleOptions): void;
        /** Pause for a fixed or sampled duration. Validation skips pauses unless think time is enabled.
         * @example await vu.sleep({ random: { min: "1s", max: "3s" } });
         */
        sleep(duration: SleepDelay): Promise<void>;
        /** Expected HTTP statuses and network errors for this user's browser requests. Each request uses the rules registered when it starts. */
        readonly allowedBrowserErrors: {
            /** Register a rule. Returns true if added. */
            add(rule: BrowserErrorRule): boolean;
            /** Remove the matching rule. Returns true if removed. */
            remove(rule: BrowserErrorRule): boolean;
        };
        /** Group requests into one timed transaction and return the callback result.
         * @example await vu.transaction("Login", async () => { await vu.get("/login"); })
         */
        transaction<T>(name: string, body: () => Promise<T>, options?: TransactionOptions): Promise<T>;
        /** Run branches concurrently and return their results in input order.
         * @example await vu.parallel([() => vu.get("/a"), () => vu.get("/b")])
         */
        parallel<const T extends readonly Branch[]>(branches: T, options?: ParallelOptions): Promise<BranchResults<T>>;
        /** Retry a failed attempt up to the configured number of additional times.
         * @example await vu.retry({ times: 2 }, async () => vu.get("/status"))
         */
        retry<T>(options: RetryOptions, body: () => Promise<T>): Promise<RetryResult<T>>;
        /** Starts registered background work; does not await its completion.
         * @example await vu.background({ key: "refresh" }, async vu => { await vu.get("/session"); });
         */
        background(options: BackgroundOptions, body: (vu: VU<S>) => Promise<void>): Promise<BackgroundHandle>;
        /** This user's own page in a real browser: on the first call bt creates a browser context
         * for the user from the profile's `browser` settings, and a page in it. A new user gets a new
         * context, so cookies, cache and storage are per user; a returning user
         * (`newUserEachIteration: false`) keeps it. Allowed in the flow, in `vu.parallel` branches,
         * setup and teardown, not in `vu.background`. Use `vu.sleep` for think time rather than
         * `page.waitForTimeout`.
         * @example const page = await vu.page(); await page.goto("/login"); await page.getByRole("button", { name: "Sign in" }).click();
         */
        page(): Promise<Playwright.Page>;
        /** The browser context of this user, the one `vu.page()` opens its page in; created from
         * the profile's `browser` settings on first use, with the same lifetime and rules as `page()`.
         * @example const context = await vu.browserContext(); const cookies = await context.cookies();
         */
        browserContext(): Promise<Playwright.BrowserContext>;
        /** The browser this user's context runs in, which other users may share. A context the
         * flow makes with its `newContext()` is the flow's to close.
         * @example const browser = await vu.browser(); const version = browser.version();
         */
        browser(): Promise<Playwright.Browser>;
        /** Copy this user's HTTP cookies (those `vu.get`, `vu.post` and the other requests received)
         * into its browser context, so the page is signed in after a login over HTTP. Each call copies
         * the cookies the HTTP client has at that moment, with their domain (a cookie for
         * `example.com` and its subdomains reaches `www.example.com`; a host-only one only its host),
         * path, `Secure`, `HttpOnly`, expiry and `SameSite`; expired ones are left out, and one
         * already in the context with the same name, domain and path is replaced. Nothing is copied
         * without this call. Resolves to the number of cookies copied. Same rules as `page()`.
         * @example await vu.post("/api/login", { json: { user: vu.vars.user, password: vu.vars.password } }); await vu.cookiesToBrowser(); const page = await vu.page(); await page.goto("/account");
         */
        cookiesToBrowser(): Promise<number>;
        /** Copy the cookies of this user's browser context into its HTTP client, so requests
         * sent with `vu.get` and its relatives carry what the page signed in with. A domain cookie
         * stays one for its subdomains, a host-only cookie stays host-only; each replaces the client's
         * cookie of the same name, domain and path. Resolves to the number of cookies copied.
         * @example await page.getByRole("button", { name: "Sign in" }).click(); await vu.cookiesFromBrowser(); await vu.get("/api/profile");
         */
        cookiesFromBrowser(): Promise<number>;
        /** Throttle this user's pages as the `browser.network` setting does, at once and for the
         * pages it opens later; kept across its iterations, not by a new user. Same rules as `page()`.
         * @example await vu.browserNetwork({ latency: "150ms", downloadKbps: 1600 });
         */
        browserNetwork(network: Native.BrowserNetwork): Promise<void>;
        /** End this iteration, virtual user or test.
         * @example if (!vu.vars.token) vu.stop("iteration");
         */
        stop(scope: "iteration" | "user" | "test"): never;
    }
    export interface FlowOptions<S extends object> {
        /** Group metrics by these flow tags. More specific tags override inherited values. */
        tags?: Record<string, string>;
        /** Name of the flow in reports. */
        name: string;
        /** Action after failure. Defaults to "stop", ending the iteration. */
        onError?: OnError;
        /** Create a fresh virtual user for each closed-model iteration (default true). A test entry can override this setting. */
        newUserEachIteration?: boolean;
        /** The flow drives a real browser with `vu.page()`, so its runs need a Playwright browser
         * server (`--browser-endpoint`). Found from the code when the flow, or a module it imports,
         * calls `page`, `browserContext`, `browser` or a cookie copy on its `vu`; set it when that is not visible,
         * or `false` to say a flow that is found does not.
         */
        browser?: boolean;
        /** Select a named environment for this run. */
        profile?: string;
        /** Override profile settings for this flow. */
        overrides?: Native.Overrides;
        /** New mutable state object per user; no shared module object may be returned. */
        state?: () => S;
        /** Run once per user before its iterations. */
        setup?: (vu: VU<S>) => Promise<void>;
        /** Run once when the user finishes gracefully, including after setup failure. */
        teardown?: (vu: VU<S>) => Promise<void>;
    }
    const flowBrand: unique symbol;
    export interface Flow { readonly [flowBrand]: true }
    /** Define a virtual-user flow with a callback that runs each iteration.
     * @example export const browse = flow({ name: "Browse catalog" }, async vu => { await vu.get("/catalog"); });
     */
    export function flow<S extends object = Record<string, unknown>>(
        options: FlowOptions<S>, body: (vu: VU<S>) => Promise<void>,
    ): Flow;
    export type Rate = number | `${number}/${"s" | "sec" | "m" | "min" | "h"}`;
    export type Stage = {
        /** Time to reach the target. */
        ramp?: Duration;
        /** Time at the target after ramping. */
        hold?: Duration;
    } & ({
        /** Target concurrent users in a closed workload. */
        users: number;
        /** Only open workloads accept an arrival rate. */
        rate?: never;
        /** Only open workloads accept an arrival rate target. */
        rampTo?: never;
    } | {
        /** Only closed workloads accept a user target. */
        users?: never;
        /** Iteration arrival rate for an open workload. */
        rate?: Rate;
        /** Target arrival rate at the end of the ramp. */
        rampTo?: Rate;
    });
    export type Workload = Omit<Native.Workload, "flow" | "stages"> & {
        /** Flow module to run in this workload. */
        flow: Flow;
        /** Successive closed-user or open-arrival load stages. */
        stages?: readonly Stage[];
    };
    export type Profile = Native.Profile;
    export interface Project {
        /** Group metrics by these project tags. More specific tags override inherited values. */
        tags?: Record<string, string>;
        /** Required runtime bindings. Values are supplied separately and never packed. */
        secrets?: readonly string[];
        /** Additional project-relative files needed by dynamic runtime code. */
        assets?: readonly string[];
        /** Display name of the project. */
        name?: string;
        /** Seed for reproducible native random choices. */
        seed?: number;
        /** Ordered regex substitutions in request sample names during load runs. */
        samplerNameRewrites?: readonly Native.SamplerNameRewrite[];
        /** Named environments supplying HTTP settings, headers, variables and data files. */
        profiles?: Readonly<Record<string, Profile>>;
        /** Named tests available to bt run --test. */
        tests: Readonly<Record<string, {
            /** Group metrics by these test tags. More specific tags override inherited values. */
            tags?: Record<string, string>;
            /** Time to run the workload. */
            duration: Duration;
            /** Maximum concurrent users across all flow entries. */
            maxUsers?: number;
            /** Select a named environment for this run. */
            profile?: string;
            /** Precision of load-run timestamps and duration metrics. Defaults to whole milliseconds. */
            metricsPrecision?: Native.MetricsPrecision;
            /** Save up to 64 KiB of response text with each failed request in the results.
             *  Defaults to true. Set it to false when responses may contain sensitive data. */
            saveFailedResponseBodies?: boolean;
            /** Evaluated once after a load run; every threshold must pass. */
            thresholds?: readonly Threshold[];
            /** Workloads and load models for this test. */
            flows: readonly Workload[];
            /** Run these flows before the workloads. */
            setup?: readonly Flow[];
            /** Run these flows after the workloads. */
            teardown?: readonly Flow[];
            /** Run the workloads together (default) or in the specified sequence. */
            order?: "together" | "sequence";
        }>>;
    }
    /** Declare profiles and the tests that run the imported flows. Every flow of a module this
     * configuration imports is a flow of the project, checked and validated with or without a test.
     * @example export default defineProject({ profiles: { local: { default: true } }, tests: { smoke: { flows: [{ flow: browse, loops: 1 }] } } });
     */
    export function defineProject(project: Project): Project;
    export type CsvOptions = Omit<Native.Csv, "file">;
    export interface CsvSource<Row> {
        /** The next row as an object with one text value per column. A row with fewer fields gets `""` for
         *  the missing ones; extra fields are ignored; blank lines are skipped (each reported once per file as a
         *  warning). Declare the columns with `csv<{ id: string; email: string }>(...)` so a misspelt `row.emial`
         *  is a type error; `bt validate` also throws for a column the file lacks, a load run gives `undefined`. */
        next(vu: VU<any>): Readonly<Row>;
        /** This user's row, kept for all its iterations. */
        user(vu: VU<any>): Readonly<Row>;
    }
    /** Open a project-relative CSV source. Call next(vu) to consume a row.
     * @example const users = csv<{ email: string }>("data/users.csv")
     */
    export function csv<Row = Record<string, string>>(path: string, options?: CsvOptions): CsvSource<Row>;
    /** A native configuration template for profile/auth fields. In a flow use vu.secret(). */
    export function secret(name: string): string;
    /** Read a configuration parameter supplied with --param or --param-file, using the fallback when absent.
     * @example env("BASE_URL", "http://localhost")
     */
    export function env(name: string, fallback?: string): string;
    export class TransportError extends Error {
        /** Native transport error code. */
        readonly code: string;
    }
    export class ScopeClosedError extends Error {}
    export class BodyUnavailableError extends Error {}
    export class ResponseExpiredError extends Error {}
}
