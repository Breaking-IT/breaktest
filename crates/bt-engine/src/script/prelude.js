"use strict";
// The objects scripts see. Everything that touches a user, a response or the outside world
// goes through a native `__name(op, ...)` function; what can be done in JavaScript is done
// here. Every object is frozen: one user's script cannot leave state behind for the next.
const text = (v) => (typeof v === "string" ? v : String(v));
const optional = (v) => (v === null || v === undefined ? undefined : text(v));
const freeze = Object.freeze;

globalThis.vars = freeze({
    get: (name) => __get(text(name)),
    put: (name, value) => __put(text(name), optional(value)),
    set: (name, value) => __put(text(name), optional(value)),
    has: (name) => __get(text(name)) !== undefined,
    remove: (name) => __put(text(name), undefined),
});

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
globalThis.console = freeze({ log: log.info, info: log.info, debug: log.debug, trace: log.debug, warn: log.warn, error: log.error });
globalThis.fail = (message) => __fail(text(message));

globalThis.vu = freeze({
    get id() { return __vu(0); },
    get number() { return __vu(0); },
    get iteration() { return __vu(1); },
    get workload() { return __vu(2); },
    get startedAt() { return new Date(__vu(3)); },
});

globalThis.response = freeze({
    get status() { return __res(0); },
    get body() { return __res(1); },
    header: (name) => __res(2, text(name)),
    get headers() {
        const out = {};
        for (const [name, value] of __res(4)) out[name] = name in out ? out[name] + ", " + value : value;
        return freeze(out);
    },
    json: () => JSON.parse(__res(1)),
    select: (selector, html) => JSON.parse(__res(3, text(selector), html === undefined ? undefined : text(html))),
    get time() { return __res(5); },
    get latency() { return __res(6); },
    get size() { return __res(7); },
    get ok() { return __res(8); },
    set ok(v) { __res(9, Boolean(v)); },
    get message() { return __res(10); },
    set message(v) { __res(11, text(v)); },
});

globalThis.request = freeze({
    get method() { return __req(0); },
    set method(v) { __req(1, text(v)); },
    get url() { return __req(2); },
    set url(v) { __req(3, text(v)); },
    get body() { return __req(4); },
    set body(v) { __req(5, text(v)); },
    header: (name) => __req(6, text(name)),
    setHeader: (name, value) => __req(7, text(name), text(value)),
    removeHeader: (name) => __req(8, text(name)),
});

globalThis.result = freeze({
    get name() { return __result(0); },
    set name(v) { __result(1, text(v)); },
    get ok() { return __result(2); },
    set ok(v) { __result(3, Boolean(v)); },
    get status() { return __result(4); },
    set status(v) { __result(5, Number(v)); },
    get message() { return __result(6); },
    set message(v) { __result(7, text(v)); },
    get body() { return __result(8); },
    set body(v) { __result(9, typeof v === "string" ? v : show(v)); },
    start: () => __result(10),
    end: () => __result(11),
    ignore: () => __result(12),
});

globalThis.stop = freeze({
    iteration: () => __stop(0),
    user: () => __stop(1),
    test: () => __stop(2),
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
    clear: () => { __cookie(2); },
});

// Dates in Java's pattern letters (yyyy-MM-dd HH:mm:ss.SSS), in the machine's time zone.
const millis = (date) => (date === undefined ? Date.now() : date instanceof Date ? date.getTime() : Number(date));
globalThis.format = (date, pattern) => __date(0, millis(date), text(pattern));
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
