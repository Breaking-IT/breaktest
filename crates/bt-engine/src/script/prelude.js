"use strict";
// The objects flows see. Everything that touches a user or the outside world goes through a
// native `__name(op, ...)` function; what can be done in JavaScript is done here. Every
// object is frozen: one user's flow cannot leave state behind for the next.
const text = (v) => (typeof v === "string" ? v : String(v));
const optional = (v) => (v === null || v === undefined ? undefined : text(v));
const freeze = Object.freeze;

const show = (v) => {
    if (typeof v === "string") return v;
    if (v instanceof Error) return v.stack || String(v);
    if (v !== null && typeof v === "object") {
        try { return JSON.stringify(v); } catch (_) { return String(v); }
    }
    return String(v);
};
const line = (args) => Array.prototype.map.call(args, show).join(" ");
globalThis.log = freeze({
    debug: (...m) => __log(0, line(m)),
    info: (...m) => __log(1, line(m)),
    warn: (...m) => __log(2, line(m)),
    error: (...m) => __log(3, line(m)),
});
globalThis.logs = globalThis.log;
globalThis.console = freeze({ log: log.info, info: log.info, debug: log.debug, trace: log.debug, warn: log.warn, error: log.error });
globalThis.fail = (message) => __fail(text(message));

globalThis.vu = freeze({
    get id() { return __vu(0); },
    get number() { return __vu(0); },
    get iteration() { return __vu(1); },
    get workload() { return __vu(2); },
    get startedAt() { return new Date(__vu(3)); },
});

globalThis.shared = freeze({
    get: (name) => __shared(0, text(name)),
    set: (name, value) => __shared(1, text(name), optional(value)),
    remove: (name) => __shared(1, text(name), undefined),
});

globalThis.files = freeze({
    read: (path) => __file(0, text(path)),
    lines: (path) => {
        const lines = __file(0, text(path)).split(/\r?\n/);
        if (lines.length > 0 && lines[lines.length - 1] === "") lines.pop();
        return lines;
    },
    append: (path, data) => { __file(1, text(path), text(data)); },
});

globalThis.cookies = freeze({
    get: (name, url) => __cookie(0, text(name), optional(url)),
    set: (cookie) => {
        if (cookie === null || typeof cookie !== "object") throw new TypeError("cookies.set takes { name, value, domain, path?, secure? }");
        __cookie(1, text(cookie.name), text(cookie.value ?? ""), optional(cookie.domain), optional(cookie.path), Boolean(cookie.secure));
    },
    delete: (cookie) => {
        if (cookie === null || typeof cookie !== "object") throw new TypeError("cookies.delete takes { name, domain, path? }");
        __cookie(5, text(cookie.name), optional(cookie.domain), optional(cookie.path));
    },
    clear: () => { __cookie(2); },
});

// `vu.auth`: credentials this user's requests carry when their URL starts with `url`, as
// JMeter's HTTP Authorization Manager keeps them per thread. A request's own `auth` comes
// first, the profile's last. Adding a URL again replaces its credentials.
const auth = freeze({
    add: (rule) => {
        if (rule === null || typeof rule !== "object") throw new TypeError("vu.auth.add takes { url, username, password, domain?, mechanism? }");
        for (const key of ["url", "username", "password"]) {
            if (rule[key] === undefined || rule[key] === null) throw new TypeError(`vu.auth.add: \`${key}\` is ${rule[key]}`);
        }
        __auth(0, text(rule.url), text(rule.username), text(rule.password), text(rule.mechanism ?? "basic"), optional(rule.domain));
    },
    remove: (url) => __auth(1, text(url)),
    clear: () => { __auth(2); },
});

// Dates in Java's pattern letters (yyyy-MM-dd HH:mm:ss.SSS), in the machine's time zone.
const millis = (date) => (date === undefined ? Date.now() : date instanceof Date ? date.getTime() : Number(date));
globalThis.format = (date, pattern) => __date(0, millis(date), text(pattern));
globalThis.timeShift = (pattern, amount, base = "") => __date(2, text(amount), text(pattern), text(base));
globalThis.parseDate = (value, pattern) => new Date(__date(1, text(value), text(pattern)));

globalThis.atob = (data) => __base64(0, text(data));
globalThis.btoa = (data) => __base64(1, text(data));

const encoding = (e) => (e === undefined ? "hex" : text(e));
globalThis.hash = (algorithm, data, enc) => __digest(text(algorithm), data, encoding(enc));
globalThis.hmac = (algorithm, key, data, enc) => __hmac(text(algorithm), key, data, encoding(enc));

const hex = (bytes) => Array.prototype.map.call(bytes, (b) => (b < 16 ? "0" : "") + b.toString(16)).join("");
globalThis.crypto = freeze({
    randomUUID: () => {
        const b = __random(16);
        b[6] = (b[6] & 15) | 64;
        b[8] = (b[8] & 63) | 128;
        const h = hex(b);
        return `${h.slice(0, 8)}-${h.slice(8, 12)}-${h.slice(12, 16)}-${h.slice(16, 20)}-${h.slice(20)}`;
    },
    getRandomValues: (array) => {
        if (!ArrayBuffer.isView(array) || array instanceof Float32Array || array instanceof Float64Array || array instanceof DataView) {
            throw new TypeError("getRandomValues takes an integer typed array");
        }
        if (array.byteLength > 65536) throw new RangeError("getRandomValues fills at most 65536 bytes");
        new Uint8Array(array.buffer, array.byteOffset, array.byteLength).set(__random(array.byteLength));
        return array;
    },
    subtle: freeze({
        digest: (algorithm, data) => {
            const name = typeof algorithm === "object" && algorithm !== null ? algorithm.name : algorithm;
            try {
                return Promise.resolve(__digest(text(name), data, "bytes").buffer);
            } catch (error) {
                return Promise.reject(error);
            }
        },
    }),
});

globalThis.xml = (() => {
    class XmlNode {
        #xml; #text;
        constructor(xml, value) { this.#xml = xml; this.#text = value; freeze(this); }
        get text() { return this.#text; }
        get xml() { return this.#xml; }
        find(path) { return __xml(1, this.#xml, text(path)).map(([value, xml]) => new XmlNode(xml, value)); }
        first(path) { return this.find(path)[0]; }
        attr(name) {
            const found = __xml(1, this.#xml, `/*/@*[name()='${text(name).replace(/'/g, "")}']`);
            return found.length > 0 ? found[0][0] : undefined;
        }
        toString() { return this.#xml; }
    }
    freeze(XmlNode.prototype);
    return freeze({ parse: (source) => { const s = text(source); return new XmlNode(s, __xml(0, s)); } });
})();

// URLSearchParams, as in browsers: form encoding, `+` for a space.
const formEncode = (s) => encodeURIComponent(s).replace(/[!'()~]/g, (c) => "%" + c.charCodeAt(0).toString(16).toUpperCase()).replace(/%20/g, "+");
const formDecode = (s) => {
    const plain = s.replace(/\+/g, " ");
    try { return decodeURIComponent(plain); } catch (_) { return plain; }
};
class URLSearchParams {
    #list = [];
    #changed;
    constructor(init, changed) {
        this.#changed = changed;
        if (init === undefined || init === null) return;
        if (typeof init === "object") {
            const pairs = typeof init[Symbol.iterator] === "function" ? init : Object.entries(init);
            for (const pair of pairs) {
                const [name, value] = pair;
                this.#list.push([text(name), text(value)]);
            }
            return;
        }
        this.#parse(text(init));
    }
    #parse(s) {
        this.#list = [];
        for (const part of (s.startsWith("?") ? s.slice(1) : s).split("&")) {
            if (part === "") continue;
            const at = part.indexOf("=");
            this.#list.push(at < 0 ? [formDecode(part), ""] : [formDecode(part.slice(0, at)), formDecode(part.slice(at + 1))]);
        }
    }
    #update() { if (this.#changed) this.#changed(this.toString()); }
    get size() { return this.#list.length; }
    append(name, value) { this.#list.push([text(name), text(value)]); this.#update(); }
    delete(name, value) {
        const n = text(name);
        this.#list = this.#list.filter(([k, v]) => !(k === n && (value === undefined || v === text(value))));
        this.#update();
    }
    get(name) { const n = text(name); const found = this.#list.find(([k]) => k === n); return found ? found[1] : null; }
    getAll(name) { const n = text(name); return this.#list.filter(([k]) => k === n).map(([, v]) => v); }
    has(name, value) { const n = text(name); return this.#list.some(([k, v]) => k === n && (value === undefined || v === text(value))); }
    set(name, value) {
        const n = text(name);
        const at = this.#list.findIndex(([k]) => k === n);
        if (at < 0) this.#list.push([n, text(value)]);
        else this.#list = this.#list.filter(([k], i) => k !== n || i === at).map((p, i) => (i === at ? [n, text(value)] : p));
        this.#update();
    }
    sort() { this.#list.sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0)); this.#update(); }
    forEach(callback, thisArg) { for (const [k, v] of this.#list) callback.call(thisArg, v, k, this); }
    *entries() { for (const pair of this.#list) yield [pair[0], pair[1]]; }
    *keys() { for (const [k] of this.#list) yield k; }
    *values() { for (const [, v] of this.#list) yield v; }
    [Symbol.iterator]() { return this.entries(); }
    toString() { return this.#list.map(([k, v]) => formEncode(k) + "=" + formEncode(v)).join("&"); }
    _reset(s) { this.#parse(s); }
}
freeze(URLSearchParams.prototype);
globalThis.URLSearchParams = URLSearchParams;

// URL, as in browsers (WHATWG); parsing and the setters are done by the `url` crate.
// Parts: href, protocol, username, password, host, hostname, port, pathname, search, hash, origin.
class URL {
    #parts;
    #params;
    constructor(href, base) {
        this.#parts = __url(0, text(href), optional(base));
    }
    static canParse(href, base) { try { __url(0, text(href), optional(base)); return true; } catch (_) { return false; } }
    static parse(href, base) { try { return new URL(href, base); } catch (_) { return null; } }
    #set(part, value) {
        this.#parts = __url(1, this.#parts[0], part, text(value));
        if (this.#params) this.#params._reset(this.#parts[8]);
    }
    get href() { return this.#parts[0]; }
    set href(v) { this.#set("href", v); }
    get protocol() { return this.#parts[1]; }
    set protocol(v) { this.#set("protocol", v); }
    get username() { return this.#parts[2]; }
    set username(v) { this.#set("username", v); }
    get password() { return this.#parts[3]; }
    set password(v) { this.#set("password", v); }
    get host() { return this.#parts[4]; }
    set host(v) { this.#set("host", v); }
    get hostname() { return this.#parts[5]; }
    set hostname(v) { this.#set("hostname", v); }
    get port() { return this.#parts[6]; }
    set port(v) { this.#set("port", v); }
    get pathname() { return this.#parts[7]; }
    set pathname(v) { this.#set("pathname", v); }
    get search() { return this.#parts[8]; }
    set search(v) { this.#set("search", v); }
    get hash() { return this.#parts[9]; }
    set hash(v) { this.#set("hash", v); }
    get origin() { return this.#parts[10]; }
    get searchParams() {
        if (!this.#params) {
            this.#params = new URLSearchParams(this.#parts[8], (s) => { this.#parts = __url(1, this.#parts[0], "search", s); });
        }
        return this.#params;
    }
    toString() { return this.#parts[0]; }
    toJSON() { return this.#parts[0]; }
}
freeze(URL.prototype);
globalThis.URL = URL;

class TextEncoder {
    get encoding() { return "utf-8"; }
    encode(input) { return __text(0, input === undefined ? "" : text(input)); }
}
freeze(TextEncoder.prototype);
globalThis.TextEncoder = TextEncoder;

class TextDecoder {
    #label;
    constructor(label) { this.#label = label === undefined ? "utf-8" : text(label); __text(2, this.#label); }
    get encoding() { return __text(2, this.#label); }
    decode(input) { return input === undefined ? "" : __text(1, input, this.#label); }
}
freeze(TextDecoder.prototype);
globalThis.TextDecoder = TextDecoder;

// structuredClone: plain data, Date, RegExp, Map, Set, ArrayBuffer and typed arrays, with
// shared and circular references kept. Functions and symbols cannot be cloned.
globalThis.structuredClone = (value) => {
    const seen = new Map();
    const clone = (v) => {
        if (typeof v === "function" || typeof v === "symbol") {
            const error = new Error(`${typeof v === "function" ? "a function" : "a symbol"} could not be cloned`);
            error.name = "DataCloneError";
            throw error;
        }
        if (v === null || typeof v !== "object") return v;
        if (seen.has(v)) return seen.get(v);
        let out;
        if (v instanceof Date) out = new Date(v.getTime());
        else if (v instanceof RegExp) out = new RegExp(v.source, v.flags);
        else if (v instanceof ArrayBuffer) out = v.slice(0);
        else if (ArrayBuffer.isView(v)) {
            const buffer = clone(v.buffer);
            out = v instanceof DataView ? new DataView(buffer, v.byteOffset, v.byteLength) : new v.constructor(buffer, v.byteOffset, v.length);
        } else if (v instanceof Map) {
            out = new Map();
            seen.set(v, out);
            for (const [k, x] of v) out.set(clone(k), clone(x));
            return out;
        } else if (v instanceof Set) {
            out = new Set();
            seen.set(v, out);
            for (const x of v) out.add(clone(x));
            return out;
        } else if (v instanceof Error) {
            out = new (globalThis[v.name] || Error)(v.message);
        } else {
            out = Array.isArray(v) ? new Array(v.length) : {};
            seen.set(v, out);
            for (const key of Object.keys(v)) out[key] = clone(v[key]);
            return out;
        }
        seen.set(v, out);
        return out;
    };
    return clone(value);
};

globalThis.__btErrors = freeze({
    TransportError: class TransportError extends Error {},
    ScopeClosedError: class ScopeClosedError extends Error {},
    BodyUnavailableError: class BodyUnavailableError extends Error {},
    ResponseExpiredError: class ResponseExpiredError extends Error {},
});
globalThis.__flowError = message => {
    const prefix=text(message).split(":",1)[0];
    const ErrorType=__btErrors[prefix] || Error;
    const error=new ErrorType(text(message)); error.name=prefix.endsWith("Error")?prefix:"Error";
    return error;
};
// Async execution context follows promises, not a mutable property on a shared VU.
const flowContextGet = globalThis.__flowContextGet;
const flowContextSet = globalThis.__flowContextSet;
// `vars`, as TypeScript projects written by earlier importers read it (`(globalThis as
// any).vars`): the running flow's `vu.vars`, which holds every variable of the user.
const scopeVars = () => {
    const c = flowContextGet();
    if (!c || !c.vu) throw __flowError("ScopeClosedError: vars is available only while a flow runs");
    return c.vu.vars;
};
const putVar = (name, value) => {
    const vars = scopeVars();
    if (value === null || value === undefined) delete vars[text(name)];
    else vars[text(name)] = text(value);
};
globalThis.vars = freeze({
    get: (name) => scopeVars()[text(name)],
    put: putVar,
    set: putVar,
    has: (name) => Object.hasOwn(scopeVars(), text(name)),
    remove: (name) => putVar(name, undefined),
});
let __activeRejections = 0;
globalThis.__flowRejection = (promise, reason, unhandled, context, vu) => {
    const root = context ? context.root : vu?.__scope;
    if (!root || root.closed) return;
    const rejected = root.rejections || (root.rejections = new Map());
    if (unhandled) {
        // Conversion occurs during the watched V8 entry, never in the Rust poll.
        let message;
        try { message = "Unhandled promise rejection: " + String(reason).slice(0,4096); }
        catch (_) { message = "Unhandled promise rejection (unprintable reason)"; }
        if (!rejected.has(promise)) __activeRejections++;
        rejected.set(promise, message);
    } else if (rejected.delete(promise)) {
        __activeRejections = Math.max(0, __activeRejections - 1);
    }
};
globalThis.__flowUnhandled = (promise, vu) => {
    const rejected = vu?.__scope?.rejections;
    if (!rejected) return __activeRejections === 0 ? null : undefined;
    // The executor itself consumes the root promise rejection.
    if (rejected.delete(promise)) __activeRejections = Math.max(0, __activeRejections - 1);
    if (!rejected.size) return __activeRejections === 0 ? null : undefined;
    return rejected.values().next().value;
};
globalThis.__flowModuleStart=()=>{flowContextSet({root:{closed:false}});};
globalThis.__flowModuleEnd=()=>{
    const root=flowContextGet()?.root;
    flowContextSet(null);
    if(!root)return undefined;
    root.closed=true;
    const first = root.rejections?.values().next().value;
    if (root.rejections) {
        __activeRejections = Math.max(0, __activeRejections - root.rejections.size);
        root.rejections.clear();
    }
    return first;
};
const flowScope = vu => {
    const c = flowContextGet();
    if (!c || c.vu !== vu || c.root.closed) throw __flowError("ScopeClosedError: flow scope is not active");
    if (c.transactions) for (const scope of c.transactions) if (scope.closed) throw __flowError("ScopeClosedError: transaction scope is closing");
    if (c.attempt && (c.attempt.failed || c.attempt.closed)) throw new Error("AttemptFailed: retry attempt ended");
    if (c.hook) throw new Error("after hooks cannot initiate asynchronous operations");
    return c;
};
const durationMs = value => {
    if(typeof value!=="string")throw new TypeError("duration must be a string such as 1s");
    let rest=value.trim(), total=0;
    if(rest==="0")return 0;
    if(!rest)throw new TypeError("duration must not be empty");
    while(rest){
        const match=/^([0-9.]+)([^0-9]*)/.exec(rest);
        if(!match)throw new TypeError("invalid duration: "+value);
        const number=Number(match[1]), unit=match[2].trim();
        let factor;
        switch(unit){case "ms":factor=1;break;case "s":factor=1000;break;case "m":case "min":factor=60000;break;case "h":factor=3600000;break;default:throw new TypeError("invalid duration unit: "+unit);}
        total+=number*factor;
        if(!Number.isFinite(number)||number<0||!Number.isFinite(total))throw new TypeError("duration must be finite and non-negative");
        rest=rest.slice(match[0].length);
    }
    return total;
};
const flowTrack = (c, promise) => {
    // The native executor already owns root work, and counts what a transaction outside a
    // retry attempt has pending (each operation passes c.tx). Only attempts need lists.
    if (!c.attempt) return promise;
    return __flowTrack(promise, [...(c.transactions||[]),c.attempt.pending], c.attempt);
};
const retryId = c => c.attempt ? c.attempt.id : -1;
globalThis.__flowRawJSON = JSON.isRawJSON || (()=>false);
globalThis.__flowBooleanValue = Function.prototype.call.bind(Boolean.prototype.valueOf);
function socketPattern(value) {
    if (typeof value === "string") return {contains:value};
    if (value instanceof Uint8Array) return {binary:Array.from(value)};
    if (value && (typeof value.exact === "string" || typeof value.regex === "string")) return value;
    throw new TypeError("Socket match expects text, Uint8Array, {exact} or {regex}");
}
function sseOperation(vu, action, {body, ...options}) {
    const c = flowScope(vu);
    return flowTrack(c, __sse(JSON.stringify({...options, action}), body, c.tx, retryId(c)));
}
function wsOperation(vu,action,{payload,match,...options},bodyUse) {
    const c=flowScope(vu);
    if (action==="send" && payload===undefined) throw new TypeError("wsSend requires a payload");
    if (match!==undefined) options.match=socketPattern(match);
    return flowTrack(c,__ws(JSON.stringify({...options,action}),payload,c.tx,retryId(c),bodyUse==="metadata",bodyUse==="readOnce"));
}
function udpSendOperation(vu, {payload, match, ...options}, bodyUse) {
    const c = flowScope(vu);
    if (payload === undefined) throw new TypeError("udpSend requires a payload");
    // JSON turns NaN into null, which reads as "not given". Keep such a value visible so
    // the sample fails with it.
    if (options.port !== undefined && !Number.isFinite(options.port)) options.port = String(options.port);
    if (options.bindPort !== undefined && !Number.isFinite(options.bindPort)) options.bindPort = String(options.bindPort);
    if (options.receiveBufferSize !== undefined && !Number.isFinite(options.receiveBufferSize)) options.receiveBufferSize = String(options.receiveBufferSize);
    if (bodyUse === "metadata" && options.response === undefined) options.response = "discard";
    return flowTrack(c, __udp(JSON.stringify(options), payload, match, c.tx, retryId(c), bodyUse === "readOnce", bodyUse === "metadata"));
}
let nextSocketGeneration = 0;
async function withSocketHandlers(vu, protocol, options, handlers, open) {
    if (!Array.isArray(handlers) || handlers.some(handler => typeof handler?.handle !== "function" || handler.match === undefined))
        throw new TypeError(protocol + " on expects an array of match handlers");
    const generation = ++nextSocketGeneration;
    const result = await open({
        ...options, generation, handlers: handlers.map(({match}) => protocol === "SSE" ? match : socketPattern(match)),
    });
    // A reused WebSocket returns 200. The transports also check the generation on every wait.
    if (!result.ok || (protocol === "WebSocket" && result.status !== 101)) return result;
    const scope = flowScope(vu);
    const background = JSON.stringify({onIterationEnd:"keep", onTestEnd:"cancel"});
    const starts = handlers.map(({handle}, index) => __background(background, async child => {
        while (true) {
            const message = await __socketMatch(options.socketId, generation, index, protocol);
            if (!message) return;
            await handle(child, message);
        }
    }, scope.tx, retryId(scope)));
    await Promise.all(starts);
    return result;
}
// Browser flows: the glue (`browser.js`), loaded only when the run has a browser flow,
// installs what `vu.page()`, `vu.browserContext()`, `vu.browser()`, the cookie copies and
// `vu.browserNetwork()` do, once.
let browserFlows = null;
globalThis.__flowInstallBrowser = implementation => {
    browserFlows = implementation;
    delete globalThis.__flowInstallBrowser;
};
const notBrowser = name => Promise.reject(new TypeError(`vu.${name}() needs a browser flow: no flow of this run drives a browser. Calls on the flow's vu are found by themselves; otherwise set browser: true in the flow's options`));
// `vu.testStartedAt` is the same for every user of the run: kept once per engine, not per user.
let testStartedAt;
// Keyed by the variables object shared by one user's foreground and background scopes: per
// rule URL (the exact URL, or the pattern as written) what it matches and its entries.
const browserErrorRules = new WeakMap();
// What a rule's `url` matches. An absolute HTTP(S) URL without `*` is that URL exactly, query
// included. Anything else is a pattern of the `browser.block` language, compiled by the engine:
// a host (`cdn.example.com`, its subdomains too, `*.example.com` only them) or a URL glob where
// `*` matches within a path segment and `**` across them (`api.example.com/v1/**`).
function browserErrorUrl(text) {
    if (typeof text !== "string" || !text.trim())
        throw new TypeError("allowedBrowserErrors requires a url: an absolute HTTP URL or a URL pattern such as `cdn.example.com` or `api.example.com/v1/**`");
    const url = !text.includes("*") && URL.parse(text);
    if (url && ["http:", "https:"].includes(url.protocol)) {
        if (url.hash) throw new TypeError("allowedBrowserErrors url: an absolute URL cannot have a fragment");
        const href = url.href;
        return {key: href, test: candidate => candidate === href};
    }
    if (url && text.includes("://"))
        throw new TypeError(`allowedBrowserErrors url: ${url.protocol} is not HTTP; give an HTTP URL or a URL pattern`);
    const regex = new RegExp(__browserUrlPattern(text));
    return {key: "pattern " + text, test: candidate => regex.test(candidate)};
}
// The entries of every rule whose URL matches `url`, or undefined. Each in-flight request keeps
// the array it got: rules replace their entries rather than change them.
function browserErrorRulesFor(vars, url) {
    const rules = browserErrorRules.get(vars);
    if (!rules || typeof url !== "string") return undefined;
    let found;
    for (const rule of rules.values()) if (rule.test(url)) found = found ? [...found, ...rule.entries] : rule.entries;
    return found;
}
function updateBrowserErrorRule(vu, rule, add) {
    flowScope(vu);
    const url = browserErrorUrl(rule?.url);
    const method = typeof rule.method === "string" ? rule.method.trim().toUpperCase() : undefined;
    if (rule.method !== undefined && !method)
        throw new TypeError("allowedBrowserErrors method must be a nonempty string when supplied");
    const value = rule.networkError ?? rule.status;
    if (rule.networkError !== undefined
        ? (rule.status !== undefined || typeof value !== "string" || !/^net::ERR_[A-Z0-9_]+$/.test(value))
        : (value !== undefined && (!Number.isInteger(value) || value < 400 || value > 599)))
        throw new TypeError("Specify either an HTTP status from 400 to 599 or an exact net::ERR_ networkError");
    let rules = browserErrorRules.get(vu.vars);
    const entries = rules?.get(url.key)?.entries || [];
    const index = entries.findIndex(entry => entry.method === method && entry.value === value);
    if ((index >= 0) === add) return false;
    if (!rules) browserErrorRules.set(vu.vars, rules = new Map());
    // Each in-flight request holds the list that applied when it started.
    const next = add ? [...entries, {method, value}] : entries.filter((_, i) => i !== index);
    if (next.length) rules.set(url.key, {test: url.test, entries: next});
    else rules.delete(url.key);
    if (!rules.size) browserErrorRules.delete(vu.vars);
    return true;
}
// Background branches share the user's state. Keep generated IDs out of user-visible state.
const traceContexts = new WeakMap();
function traceHex(bytes) {
    let id;
    do { id = hex(__random(bytes)); } while (/^0+$/.test(id));
    return id;
}
const FlowVu = freeze({
    traceHeaders(group, legacyRequestId = false) {
        let context = traceContexts.get(this.state);
        if (!context || context.iteration !== this.iteration) {
            context = {iteration: this.iteration, ids: new Map()};
            traceContexts.set(this.state, context);
        }
        let trace = context.ids.get(group);
        if (!trace) {
            trace = traceHex(16);
            context.ids.set(group, trace);
        }
        const span = traceHex(8);
        const headers = {traceparent: `00-${trace}-${span}-01`};
        if (legacyRequestId) headers["request-id"] = `|${trace}.${span}`;
        return headers;
    },
    get allowedBrowserErrors() {
        return {
            add: rule => updateBrowserErrorRule(this, rule, true),
            remove: rule => updateBrowserErrorRule(this, rule, false),
        };
    },
    get testStartedAt() { return testStartedAt ??= __vu(4); },
    // `site` is added by the compiler: the call's place in the source and which of its
    // options can differ between calls. The options go to the engine as they are; it reads
    // them all once for a site, and after that only the ones that can differ.
    request(method, path, opts, site) {
        const c = flowScope(this);
        if (path === undefined) throw new TypeError("request path is undefined");
        let o = opts || undefined, after, binary = false;
        if (o !== undefined) {
            after = o.after;
            if (after !== undefined) {
                if (typeof after !== "function") throw new TypeError("after must be a synchronous function");
                if (after.constructor.name === "AsyncFunction") throw new TypeError("after must be synchronous");
            }
            const body = o.body;
            if (body instanceof Uint8Array) {
                // Capture the view as a top-level option even for inherited body properties.
                o = {...o, body};
                binary = true;
            }
        }
        // Read inherited callbacks and binary bodies before copying the options.
        // Transaction tags may differ between invocations of the same call site.
        if (c.tags) {
            const tags = opts?.tags;
            if (tags !== undefined && (!tags || typeof tags !== "object" || Array.isArray(tags))) throw new TypeError("request tags must be an object");
            o = {...o, tags: {...c.tags, ...tags}};
            site = undefined;
        }
        const native = site !== undefined && typeof site.id === "number"
            ? __send(text(method), text(path), o, after, c.tx, c.attempt ? c.attempt.id : -1, site.id, binary ? 0 : site.mode, site, site.responseMask)
            : __send(text(method), text(path), o, after, c.tx, c.attempt ? c.attempt.id : -1, 0, 0, undefined, 15);
        // Track the original promise; no forwarding promise is needed for native-only requests.
        return flowTrack(c,native);
    },
    get(path, opts, site) { return this.request("GET", path, opts, site); },
    post(path, opts, site) { return this.request("POST", path, opts, site); },
    put(path, opts, site) { return this.request("PUT", path, opts, site); },
    patch(path, opts, site) { return this.request("PATCH", path, opts, site); },
    delete(path, opts, site) { return this.request("DELETE", path, opts, site); },
    head(path, opts, site) { return this.request("HEAD", path, opts, site); },
    sample(name, responseTimeMs, successful = true, options) {
        const c = flowScope(this);
        if (typeof name !== "string") throw new TypeError("sample name must be a string");
        let timestamp, fields;
        if (typeof successful !== "boolean") {
            if (options !== undefined) throw new TypeError("sample success must be a boolean");
            if (successful instanceof Date || typeof successful === "number") timestamp = successful;
            else options = successful;
            successful = true;
        }
        if (c.tags && options === undefined) options = {};
        if (options !== undefined) {
            if (options === null || typeof options !== "object" ||
                (Object.getPrototypeOf(options) !== Object.prototype && Object.getPrototypeOf(options) !== null))
                throw new TypeError("sample expects an options object");
            const {timestamp: end, ...metadata} = options;
            if (c.tags) metadata.tags = {...c.tags, ...metadata.tags};
            timestamp = end ?? timestamp;
            // A standalone HTTP status can cross the host boundary as a number.
            const keys = Object.keys(metadata);
            if (keys.length === 1 && keys[0] === "status" && Number.isInteger(metadata.status)) {
                fields = metadata.status;
            } else {
                for (const key of keys) {
                    const value = metadata[key];
                    if (key === "tags" || key === "metadata") continue;
                    if (value === undefined || typeof value === "boolean" || typeof value === "string" || Number.isFinite(value)) continue;
                    throw new TypeError("Invalid sample option: " + key);
                }
                fields = JSON.stringify(metadata);
            }
        }
        __sample(name, responseTimeMs, timestamp instanceof Date ? timestamp.getTime() : timestamp, c.tx, retryId(c), fields, successful);
    },
    sseConnect(options) {
        if (options.on === undefined) return sseOperation(this, "connect", options);
        const {on, ...connection} = options;
        return flowTrack(flowScope(this), withSocketHandlers(this, "SSE", connection, on,
            registered => sseOperation(this, "connect", registered)));
    },
    sseReceive(options) { return sseOperation(this, "receive", options); },
    sseClose(options) { return sseOperation(this, "close", options); },
    wsConnect({on, ...options}) {
        if (on === undefined) return wsOperation(this, "connect", options);
        return flowTrack(flowScope(this), withSocketHandlers(this, "WebSocket", options, on,
            registered => wsOperation(this, "connect", registered)));
    },
    wsSend(options,bodyUse) {return wsOperation(this,"send",options,bodyUse);},
    wsReceive(options,bodyUse) {return wsOperation(this,"receive",options,bodyUse);},
    wsClose(options) {return wsOperation(this,"close",options);},
    udpBind(options) {
        const c = flowScope(this);
        return flowTrack(c, __udpControl(JSON.stringify({...options, action:"bind"}), c.tx, retryId(c)).then(JSON.parse));
    },
    udpClose({socketId}) {
        const c = flowScope(this);
        return flowTrack(c, __udpControl(JSON.stringify({socketId, action:"close"}), c.tx, retryId(c)));
    },
    udpSend(options, bodyUse) {
        if (options.on === undefined) return udpSendOperation(this, options, bodyUse);
        if (!options.socketId || options.closeSocket) throw new TypeError("UDP Match requires a named socket that stays open");
        const {on, ...send} = options;
        return flowTrack(flowScope(this), withSocketHandlers(this, "UDP", send, on,
            registered => udpSendOperation(this, registered, bodyUse)));
    },
    udpReceive({socketId, match, name, timeout, failOnTimeout, closeSocket, response, report}, bodyUse) {
        const c = flowScope(this);
        if (!socketId) throw new TypeError("udpReceive requires a socketId");
        if (bodyUse === "metadata" && response === undefined) response = "discard";
        return flowTrack(c, __udp(JSON.stringify({socketId, name, timeout, failOnTimeout, closeSocket, response, report}),
            undefined, match, c.tx, retryId(c), bodyUse === "readOnce", bodyUse === "metadata"));
    },
    sleep(duration) {
        const c = flowScope(this);
        const plain = typeof duration === "string";
        return flowTrack(c, __sleep(plain ? duration : JSON.stringify(duration), c.tx, retryId(c), plain, arguments[1] === terminalSleep));
    },
    async transaction(name, body, options = {}, source) {
        const timing = options.timing ?? "elapsed";
        if (!["elapsed", "sumSamples", "excludeTimers"].includes(timing)) throw new TypeError("Unknown transaction timing: " + timing);
        const c = flowScope(this);
        if (options.tags !== undefined && (!options.tags || typeof options.tags !== "object" || Array.isArray(options.tags))) throw new TypeError("transaction tags must be an object");
        const tags = options.tags === undefined ? c.tags : {...c.tags, ...options.tags};
        const t = __txBegin(text(name), c.tx, c.attempt ? c.attempt.id : -1, timing, tags && JSON.stringify(tags));
        const owned = new Set(), nested = {...c, tx:t, transactions:[...(c.transactions || []), owned]};
        // In a run with a browser flow: the transaction the browser's requests belong to.
        if (tags) nested.tags = tags;
        const frame = browserFlows ? browserFlows.frameOpen(c, t, undefined, text(name), source) : undefined;
        if (frame) nested.frame = frame;
        let pending, value, error, failed=false;
        flowContextSet(nested);
        try { pending = body(); } catch(e) { failed=true; error = e; }
        finally { flowContextSet(c); }
        try { value = await pending; } catch(e) { failed=true; error = e; }
        owned.closed=true;
        // Fast path: when no retry-tracked promises or browser frame are pending, combine
        // `__txWait` + `__txEnd` into a single FFI call (`__txFinish`).
        let waiting;
        if (!owned.size && !frame) {
            waiting = __txFinish(t, failed);
            if (!waiting) {
                if (failed) {
                    if (error !== null && (typeof error === "object" || typeof error === "function") && !Object.prototype.hasOwnProperty.call(error, "__btTransaction")) {
                        try { Object.defineProperty(error, "__btTransaction", {value: t, enumerable: false, configurable: true}); } catch(_) {}
                    }
                    throw error;
                }
                return value;
            }
        } else {
            waiting = __txWait(t);
        }
        if (owned.size || waiting) {
            if (!failed) {failed=true; error = new Error("transaction returned with unawaited operations");}
            __flowDrain(true);
            try {
                while(owned.size || waiting) {
                    await Promise.allSettled(waiting ? [...owned, waiting] : [...owned]);
                    waiting = __txWait(t);
                }
            } finally {__flowDrain(false);}
        }
        // Response bodies still on their way, and what it reports of the browser: its error
        // and a screenshot, taken after its end.
        if (frame) { const ending = browserFlows.frameClose(frame, t, failed, error); if (ending) await ending; }
        __txEnd(t, failed);
        if (failed) {
            // Which transaction the error came out of, for the engine's diagnostic: the
            // innermost one that failed with it (a transaction around it leaves the mark).
            if (error !== null && (typeof error === "object" || typeof error === "function") && !Object.prototype.hasOwnProperty.call(error, "__btTransaction")) {
                try { Object.defineProperty(error, "__btTransaction", {value: t, enumerable: false, configurable: true}); } catch(_) {}
            }
            throw error;
        }
        return value;
    },
    async parallel(branches, options = {}, discardBranches) {
        const c = flowScope(this);
        if (!Array.isArray(branches)) throw new TypeError("parallel takes an array of branches");
        // A branch is a callback. A request written directly in the array literal reaches here
        // as one too: the compiler writes it as `() => vu.get(…)`. Any other promise has
        // already started; it is awaited with the block, outside its concurrency limit.
        let started = 0;
        for (let i = 0; i < branches.length; i++) {
            const b = branches[i];
            if (typeof b === "function") continue;
            if (b === null || typeof b !== "object" || typeof b.then !== "function") throw new TypeError("a parallel branch is a callback, such as () => vu.get(…) or async () => { … }, or a request written in the array, such as vu.get(…)");
            started++;
        }
        const limit = options.concurrency === undefined ? Math.max(1, branches.length) : options.concurrency;
        if (!Number.isInteger(limit) || limit <= 0) throw new TypeError("concurrency must be a positive integer");
        const discard = discardBranches instanceof WeakMap ? discardBranches : null;
        const results = new Array(branches.length); let next = 0, failed = false, first;
        const fail = e => { if (!failed) { failed = true; first = e; __flowDrain(true); } };
        const run = async () => {
            while (!failed && !c.root.closed && next < branches.length) {
                const i = next++;
                if (started && typeof branches[i] !== "function") continue;
                try {
                    if (discard) {
                        const branch = branches[i], unused = discard.get(branch);
                        results[i] = await (unused ? unused() : Reflect.apply(branch, branches, []));
                    } else {
                        results[i] = await branches[i]();
                    }
                }
                catch(e) { fail(e); }
            }
        };
        // Array.from on an array-like takes V8's slow generic path; a loop starts the same runners in order.
        const runners = [];
        if (started) for (let i = 0; i < branches.length; i++) {
            const b = branches[i];
            if (typeof b !== "function") runners.push(Promise.resolve(b).then(value => { results[i] = value; }, fail));
        }
        for (let k = Math.min(limit, branches.length - started); k > 0; k--) runners.push(run());
        await Promise.all(runners);
        if (failed) {__flowDrain(false); throw first;}
        return results;
    },
    async background(options, body) {
        const c=flowScope(this);
        if(!options || typeof options.key!=="string" || !options.key) throw new TypeError("background requires a stable key");
        const key=await flowTrack(c,__background(JSON.stringify(options),body,c.tx,retryId(c)));
        return freeze({join:()=>{const c=flowScope(this);return flowTrack(c,__backgroundControl(key,"join",c.tx,retryId(c)));},stop:(mode="drain")=>{const c=flowScope(this);return flowTrack(c,__backgroundControl(key,mode,c.tx,retryId(c)));}});
    },
    async retry(options, body) {
        const c = flowScope(this), times=options.times;
        if(!Number.isInteger(times)||times<0) throw new TypeError("retry times must be a non-negative integer");
        const backoff=options.backoff===undefined?1:options.backoff;
        if(!Number.isFinite(backoff)||backoff<1) throw new TypeError("retry backoff must be at least 1");
        const wait=options.wait===undefined?undefined:durationMs(options.wait);
        const report=options.report || "all";
        if(report!=="all"&&report!=="last") throw new TypeError("retry report must be all or last");
        let error;
        for(let n=0;n<=times;n++) {
            const attempt={id:__retryBegin(n+1,report==="last"&&n<times,c.attempt?c.attempt.id:-1,c.tx),failed:false,pending:new Set()};
            let pending, value;
            const inner = {...c,attempt}, frame = browserFlows ? browserFlows.frameOpen(c, -1, attempt, undefined) : undefined;
            if (frame) inner.frame = frame;
            flowContextSet(inner);
            try { pending=body(); } catch(e) { attempt.failed=true;error=e; }
            finally {flowContextSet(c);}
            if(pending!==undefined) {try{value=await pending;}catch(e){attempt.failed=true;error=e;}}
            attempt.closed=true;
            if (attempt.pending.size) {
                if (!attempt.failed) { attempt.failed=true; error=new Error("retry returned with unawaited operations"); }
                __flowDrain(true);
                try {await Promise.allSettled([...attempt.pending]);} finally {__flowDrain(false);}
            }
            if (frame) { const bodies = browserFlows.frameClose(frame, -1); if (bodies) await bodies; }
            const success=!attempt.failed,last=n===times;
            __retryEnd(attempt.id,success||last,!success&&!last);
            if(success) return {ok:true,value};
            if(!last&&wait!==undefined) await this.sleep(String(wait*Math.pow(backoff,n))+"ms");
        }
        if(this.__onError!=="continue") this.stop(this.__onError==="stopTest"?"test":this.__onError==="stopUser"?"user":"iteration");
        return {ok:false,error:error||new Error("retry exhausted")};
    },
    stop(scope = "iteration") {
        const c = flowScope(this); c.root.closed = true;
        __flowStop(scope);
        throw new Error("ScopeClosedError: " + scope);
    },
    fail(message) { throw new Error(text(message)); },
    secret(name) { const c=flowContextGet();if(!c||c.vu!==this||c.root.closed)throw __flowError("ScopeClosedError: flow scope is not active");return __secret(text(name),c.tx); },
    csv(path, options = {}, keep = false) {
        const c = flowScope(this);
        const read = () => {
            // The transaction: a validation shows the row as read in it.
            const row = __flowCsv(text(path), JSON.stringify(options), c.tx);
            // Load runs return the plain JS object directly; validation runs return a "!"-prefixed JSON string.
            return typeof row === "string"
                ? (row.charCodeAt(0) === 33 ? csvGuard(path, JSON.parse(row.slice(1))) : JSON.parse(row))
                : row;
        };
        if (!keep && options?.advance !== "user") return read();
        // `user(vu)` or `advance: "user"`: the user's first call takes a row, later calls (in
        // any iteration or background branch of the user) get that same row. Kept by `vars`,
        // which a user's branches share and a new user does not.
        let held = csvHeld.get(this.vars);
        if (!held) csvHeld.set(this.vars, held = new Map());
        const key = text(path) + "\n" + JSON.stringify(options);
        if (!held.has(key)) held.set(key, read());
        return held.get(key);
    },
    page() { return browserFlows ? browserFlows.page(this) : notBrowser("page"); },
    browserContext() { return browserFlows ? browserFlows.browserContext(this) : notBrowser("browserContext"); },
    browser() { return browserFlows ? browserFlows.browser(this) : notBrowser("browser"); },
    cookiesToBrowser() { return browserFlows ? browserFlows.cookiesToBrowser(this) : notBrowser("cookiesToBrowser"); },
    cookiesFromBrowser() { return browserFlows ? browserFlows.cookiesFromBrowser(this) : notBrowser("cookiesFromBrowser"); },
    browserNetwork(network) { return browserFlows ? browserFlows.browserNetwork(this, network) : notBrowser("browserNetwork"); },
    cookies,
    auth,
    log,
});
const csvHeld = new WeakMap();
const csvGuard = (path, row) => new Proxy(row, {
    get(target, key, receiver) {
        if (typeof key === "symbol" || key in target || key === "then" || key === "toJSON") return Reflect.get(target, key, receiver);
        throw new Error(`CSV ${path} has no column "${key}" (columns: ${Object.keys(target).join(", ")})`);
    },
});
// `vars` holds the user's variables: the engine fills it with the profile's when the user
// starts and adds each extracted value when a request settles.
// Background scopes share their user's object.
const flowVars = (vu, vars) => Object.defineProperty(vu, "vars", {value:vars, enumerable:true});
// What a user is (`vu.slot`, `vu.flow`, ...) is set when it is made; what changes with each
// iteration, by `__flowStart`. A background scope starts with its user's.
globalThis.__flowVu = (id, slot, userStartedAt, flow, workload) => flowVars(Object.assign(Object.create(FlowVu), {id, iteration:0, slot, slotIteration:0, userStartedAt, iterationStartedAt:userStartedAt, flow, workload, state:{}}), Object.create(null));
globalThis.__flowChild = parent => flowVars(Object.assign(Object.create(FlowVu), {id:parent.id,iteration:parent.iteration,slot:parent.slot,slotIteration:parent.slotIteration,userStartedAt:parent.userStartedAt,iterationStartedAt:parent.iterationStartedAt,flow:parent.flow,workload:parent.workload,state:parent.state,__initialized:true,__background:true}), parent.vars);
const flowStates = new WeakSet();
// A direct call to another flow still awaits its sleep inside the caller.
const terminalSleep = Symbol();
const terminalBodies = new WeakMap();
globalThis.__btRunBody = body => terminalBodies.get(body) ?? body;
globalThis.__btTailBody = make => {
    const body = make();
    terminalBodies.set(body, make(terminalSleep));
    return body;
};
globalThis.__flowStart = (vu, main, iteration, phase, slotIteration) => {
    const previous = flowContextGet();
    const root = {closed:false, responses:null};
    flowContextSet({vu, root, tx:-1, hook:false});
    vu.iteration = iteration;
    vu.slotIteration = slotIteration;
    // The setup and each iteration start one; teardown and background branches keep theirs.
    // A wall-clock correction, or V8 reading a coarser clock than the host on Windows,
    // must not place this iteration before the user or a previous iteration.
    if (phase === "setup" || phase === "iteration") vu.iterationStartedAt = Math.max(vu.iterationStartedAt, Date.now());
    vu.__scope = root;
    try {
        if (vu.__initializationFailed) {if(phase==="teardown")return Promise.resolve();throw new Error("StateInitializationError: state factory previously failed");}
        if (!vu.__initialized) {
            try { vu.state = main.__options?.state ? main.__options.state() : {}; if(!vu.state || typeof vu.state!=="object" || typeof vu.state.then==="function") throw new TypeError("state factory must synchronously return an object"); if(flowStates.has(vu.state)) throw new TypeError("state factory returned an object shared with another user"); flowStates.add(vu.state); }
            catch(e) { vu.__initializationFailed = true; throw new Error("StateInitializationError: " + e); }
            vu.__initialized = true;
        }
        const options = main.__options || {};
        vu.__onError = options.onError || "stop";
        __flowPolicy(options.onError);
        // A browser flow's end waits, briefly, for the response bodies it still fetches.
        const settled = run => browserFlows ? browserFlows.settle(vu, run, phase === "iteration") : run;
        if (phase === "setup") return options.setup ? settled(Promise.resolve(options.setup(vu))) : Promise.resolve();
        if (phase === "teardown") return options.teardown ? settled(Promise.resolve(options.teardown(vu))) : Promise.resolve();
        return settled(Promise.resolve(main(vu))).catch(error=>{root.closed=true;throw error;});
    } finally { flowContextSet(previous); }
};
// The iteration's end, before its scope closes: the browser's page metrics are final.
globalThis.__flowBrowserFinish = vu => { if (browserFlows) browserFlows.finish(vu); };
// The user ended: what of its browser session a new user can take over, if anything.
globalThis.__flowBrowserRelease = vu => browserFlows ? browserFlows.release(vu) : undefined;
globalThis.__flowClose = vu => {
    const root=vu.__scope;
    if (!root) return;
    root.closed=true;
    // Made by the first cached body of the scope.
    if (root.responses) {
        for (const ref of root.responses) {
            const data=ref.deref();
            if(data) {data.cachedText=data.cachedJson=undefined;data.hasText=data.hasJson=false;data.root=null;}
        }
        root.responses.clear();
    }
    if(root.rejections){__activeRejections=Math.max(0,__activeRejections-root.rejections.size);root.rejections.clear();}
    if (browserFlows) browserFlows.close(vu);
};
// A handle's data is a private field stamped on it: no WeakMap entry per response.
const [responseHandle,responseData]=(()=>{
    class Stamp{constructor(target){return target;}}
    class Handle extends Stamp{
        #data;
        constructor(target,data){super(target);this.#data=data;}
        static of(response){
            if(response===null||typeof response!=="object"||!(#data in response))throw new TypeError("invalid response receiver");
            return response.#data;
        }
    }
    return [(target,data)=>new Handle(target,data),Handle.of];
})();
const registerCache = data => {
    if (!data.cacheRef) {
        const root = data.root;
        root.cacheRegistrations = (root.cacheRegistrations || 0) + 1;
        if (root.cacheRegistrations % 256 === 0 && root.responses)
            for (const ref of root.responses) if (!ref.deref()) root.responses.delete(ref);
        data.cacheRef = new WeakRef(data);
        (root.responses || (root.responses = new Set())).add(data.cacheRef);
    }
};
const extractedHandler=freeze({
    get(target,key){return typeof key==="string"?__flowRead(responseData(target.owner).id,7,key):undefined;},
    set(){throw new TypeError("response values are readonly");},
});
function consumeBody(receiver,field){
    const data=responseData(receiver), result=__flowRead(data.id,field);
    data.cachedText=data.cachedJson=undefined;
    data.hasText=data.hasJson=false;
    return result;
}
function responseScalar(receiver, key, field) {
    const data = responseData(receiver);
    if (!data.hasScalars) return __flowRead(data.id, field);
    if (!data.root || data.root.closed || flowContextGet()?.root !== data.root)
        throw __flowError("ResponseExpiredError: response scope ended");
    return data[key];
}
const FlowResponse=freeze({
    get request(){
        const data=responseData(this);
        if (!data.request) {
            if (!__flowRead(data.id,17)) return undefined;
            const owner=this, id=data.id;
            // Keep the native response reachable while a script holds only its request view.
            data.request=freeze({
                get method(){return __flowRead(responseData(owner).id,12);},
                get url(){return __flowRead(id,13);},
                header(name){return __flowRead(id,14,text(name));},
                text(){return __flowRead(id,15);},
                bytes(){return __flowRead(id,16);},
            });
        }
        return data.request;
    },
    get ok(){return responseScalar(this,"ok",1);},
    get latency(){return responseScalar(this,"latency",2);},
    get size(){return responseScalar(this,"size",3);},
    get status(){return responseScalar(this,"status",4);},
    get duration(){return responseScalar(this,"duration",5);},
    get extracted(){
        const data=responseData(this);
        if(!data.extracted){const target=Object.create(null);Object.defineProperty(target,"owner",{value:this,configurable:true});data.extracted=new Proxy(target,extractedHandler);}
        return data.extracted;
    },
    bytes(){return __flowRead(responseData(this).id,10);},
    header(name){return __flowRead(responseData(this).id,8,text(name));},
    text(){const data=responseData(this);if(data.hasText){__flowRead(data.id,0);return data.cachedText;}const t=__flowRead(data.id,9);data.cachedText=t;data.hasText=true;registerCache(data);return t;},
    json(){const data=responseData(this);if(data.hasJson){__flowRead(data.id,0);return data.cachedJson;}const raw=data.hasText?(__flowRead(data.id,0),data.cachedText):__flowRead(data.id,9);const parsed=JSON.parse(raw);data.cachedJson=parsed;data.hasJson=true;registerCache(data);return parsed;},
    releaseBody(){consumeBody(this,6);},
    takeBytes(){return consumeBody(this,11);},
});
globalThis.__flowResponse = (id,vu,ok,status,latency,duration,size) => freeze(responseHandle(Object.create(FlowResponse), ok === undefined
    ? {id,root:vu.__scope,hasScalars:false}
    : {id,root:vu.__scope,hasScalars:true,ok,status,latency,duration,size}));
globalThis.__flowAfter = (callback, response, failures, vu) => {
    const previous = flowContextGet();
    flowContextSet({vu,root:vu.__scope,hook:true});
    let active = true, set;
    const open = () => { if (!active) throw __flowError("ScopeClosedError: sample is finalized"); };
    // Milliseconds: finite, 0 or more, and small enough to be a Rust Duration.
    const ms = (value, what) => {
        if (typeof value !== "number" || !Number.isFinite(value) || value < 0 || value > Number.MAX_SAFE_INTEGER)
            throw new TypeError(`${what} takes a number of milliseconds, 0 or more; got ${text(value)}`);
        return value;
    };
    const sample = freeze({
        fail(message) {
            open();
            if (failures.length < 64) failures.push(text(message).slice(0,4096));
        },
        setDuration(value) { open(); (set ||= {}).duration = ms(value, "setDuration"); },
        setLatency(value) { open(); (set ||= {}).latency = ms(value, "setLatency"); },
        setStatus(value) {
            open();
            if (!Number.isInteger(value) || value < 100 || value > 599) throw new TypeError(`setStatus takes a status code from 100 to 599; got ${text(value)}`);
            (set ||= {}).status = value;
        },
    });
    try {
        const result = callback(response, sample);
        if (result && typeof result.then === "function") throw new Error("after returned a promise/thenable");
    } catch(e) { failures.push("after-script error: " + text(e)); }
    finally { active = false; flowContextSet(previous); }
    return set;
};
