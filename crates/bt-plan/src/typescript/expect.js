// Playwright's `expect` for flows (`import { expect } from "breaktest"`), part of the module the
// compiler provides. Web-first assertions on a locator or a page are Playwright's own: they go to
// the browser as `frame.expect` (what @playwright/test sends), which retries them until they hold
// or their timeout (5 s unless `timeout` or `expect.configure` says otherwise) ends, with
// Playwright's text matching (whitespace, `ignoreCase`, arrays per element). Assertions on any
// other value (`toBe`, `toEqual`, ...) check once, as in Playwright. A failed assertion throws
// an Error with Playwright's kind of message: it fails its transaction, as a thrown error does.
const __btExpect = (() => {
    "use strict";
    const DEFAULT_TIMEOUT = 5000;
    // What Playwright reports when a web-first assertion found no element.
    const NOT_FOUND = "Error: element(s) not found";
    const isRegExp = (v) => Object.prototype.toString.call(v) === "[object RegExp]";
    const isLocator = (v) => v !== null && typeof v === "object" && typeof v._expect === "function" && typeof v.locator === "function" && typeof v.waitFor === "function";
    const isPage = (v) => v !== null && typeof v === "object" && typeof v.mainFrame === "function" && typeof v.goto === "function";
    const isResponse = (v) => v !== null && typeof v === "object" && "status" in v && (typeof v.ok === "function" || typeof v.ok === "boolean");

    const show = (v) => {
        if (typeof v === "string") return JSON.stringify(v);
        if (isRegExp(v)) return String(v);
        if (typeof v === "function") return "[Function]";
        if (typeof v === "bigint") return v + "n";
        if (v === undefined) return "undefined";
        if (typeof v === "number" && !Number.isFinite(v)) return String(v);
        try {
            return JSON.stringify(v, (_, x) => (isRegExp(x) ? String(x) : x === undefined ? "<undefined>" : x)) ?? String(v);
        } catch (_) {
            return String(v);
        }
    };

    // ---- equality, as Jest and Playwright define it ----
    const equals = (a, b, strict, seen = []) => {
        if (Object.is(a, b)) return true;
        if (typeof a !== "object" || typeof b !== "object" || a === null || b === null) return false;
        if (isRegExp(a) || isRegExp(b)) return isRegExp(a) && isRegExp(b) && String(a) === String(b);
        if (a instanceof Date || b instanceof Date) return a instanceof Date && b instanceof Date && a.getTime() === b.getTime();
        // An error's name and message are not enumerable: compare them as Jest does.
        if (a instanceof Error || b instanceof Error) {
            if (!(a instanceof Error && b instanceof Error) || a.name !== b.name || a.message !== b.message) return false;
            if (strict && Object.getPrototypeOf(a) !== Object.getPrototypeOf(b)) return false;
        }
        if (Array.isArray(a) !== Array.isArray(b)) return false;
        if (strict && Object.getPrototypeOf(a) !== Object.getPrototypeOf(b)) return false;
        if (seen.some(([x, y]) => x === a && y === b)) return true;
        seen = [...seen, [a, b]];
        if (a instanceof Map && b instanceof Map) {
            if (a.size !== b.size) return false;
            for (const [k, v] of a) if (!b.has(k) || !equals(v, b.get(k), strict, seen)) return false;
            return true;
        }
        if (a instanceof Set && b instanceof Set) {
            if (a.size !== b.size) return false;
            for (const v of a) if (![...b].some((w) => equals(v, w, strict, seen))) return false;
            return true;
        }
        if (Array.isArray(a)) {
            if (a.length !== b.length) return false;
            for (let i = 0; i < a.length; i++) {
                if (strict && (i in a) !== (i in b)) return false;
                if (!equals(a[i], b[i], strict, seen)) return false;
            }
            return true;
        }
        // `toEqual` ignores properties that are undefined; `toStrictEqual` does not.
        const keys = (o) => Object.keys(o).filter((k) => strict || o[k] !== undefined);
        const ka = keys(a), kb = keys(b);
        if (ka.length !== kb.length) return false;
        return ka.every((k) => Object.prototype.hasOwnProperty.call(b, k) && equals(a[k], b[k], strict, seen));
    };
    const matchesObject = (actual, expected) => {
        if (typeof expected !== "object" || expected === null || isRegExp(expected) || expected instanceof Date) return equals(actual, expected, false);
        if (typeof actual !== "object" || actual === null) return false;
        if (Array.isArray(expected)) return Array.isArray(actual) && actual.length === expected.length && expected.every((e, i) => matchesObject(actual[i], e));
        return Object.keys(expected).every((k) => k in actual && matchesObject(actual[k], expected[k]));
    };
    const path = (p) => (Array.isArray(p) ? p.map(String) : String(p).replace(/\[(\w+)\]/g, ".$1").split(".").filter((x) => x !== ""));

    // ---- what Playwright's matchers send to the browser ----
    const textValue = (expected, options) => {
        if (isRegExp(expected)) return { regexSource: expected.source, regexFlags: expected.flags, ...options };
        if (typeof expected !== "string") throw new Error(`expected a string or a regular expression, got ${show(expected)}`);
        return { string: expected, ...options };
    };
    const texts = (expected, options) => (Array.isArray(expected) ? expected : [expected]).map((e) => textValue(e, options));

    class Assertions {
        constructor(subject, message, timeout, negated, wrap) {
            this._subject = subject;
            this._message = message;
            this._timeout = timeout;
            this._negated = negated;
            // `resolves` / `rejects`: the value to assert on comes from a promise first.
            this._wrap = wrap;
        }
        get not() { return new Assertions(this._subject, this._message, this._timeout, !this._negated, this._wrap); }
        get resolves() {
            return new Assertions(this._subject, this._message, this._timeout, this._negated, async (s) => await s);
        }
        get rejects() {
            return new Assertions(this._subject, this._message, this._timeout, this._negated, async (s) => {
                try { await s; } catch (error) { return error; }
                throw this._error("rejects", "a promise that rejects", "it resolved");
            });
        }

        _what(subject) {
            if (isLocator(subject)) return "locator";
            if (isPage(subject)) return "page";
            return "received";
        }
        _error(matcher, expected, received, extra = []) {
            const lines = [`expect(${this._what(this._subject)}).${this._negated ? "not." : ""}${matcher}() failed`, ""];
            if (isLocator(this._subject)) lines.push(`Locator:  ${String(this._subject)}`);
            if (expected !== undefined) lines.push(`Expected: ${this._negated ? "not " : ""}${expected}`);
            if (received !== undefined) lines.push(`Received: ${received}`);
            lines.push(...extra);
            const text = this._message ? `${this._message}\n\n${lines.join("\n")}` : lines.join("\n");
            const error = new Error(text);
            error.name = "Error";
            return error;
        }

        // A check of a value, once: `pass` says whether it holds.
        _check(matcher, test, expected, received) {
            const run = (subject) => {
                const pass = test(subject);
                if (pass === this._negated) throw this._error(matcher, expected === undefined ? undefined : expected(subject), received ? received(subject) : show(subject));
            };
            if (this._wrap) return this._wrap(this._subject).then(run);
            return run(this._subject);
        }

        // A web-first assertion: Playwright's `frame.expect` for a locator or a page.
        async _web(matcher, target, expression, params = {}, timeoutOptions) {
            const subject = this._wrap ? await this._wrap(this._subject) : this._subject;
            const kind = target === "page" ? isPage(subject) : target === "response" ? isResponse(subject) : isLocator(subject);
            if (!kind) {
                const wanted = { page: "a page", locator: "a locator", response: "a response" }[target];
                throw this._error(matcher, undefined, undefined, [`${matcher}() needs ${wanted}, got ${show(subject)}`]);
            }
            const timeout = timeoutOptions?.timeout ?? this._timeout;
            const on = target === "page" ? subject.mainFrame() : subject;
            const result = await on._expect(expression, { ...params, isNot: this._negated, timeout });
            if (result.matches !== this._negated) return;
            const expected = params.expectedText
                ? params.expectedText.length === 1 && !expression.endsWith(".array")
                    ? show(params.expectedText[0].regexSource !== undefined ? new RegExp(params.expectedText[0].regexSource, params.expectedText[0].regexFlags) : params.expectedText[0].string)
                    : show(params.expectedText.map((t) => (t.regexSource !== undefined ? new RegExp(t.regexSource, t.regexFlags) : t.string)))
                : params.expectedNumber !== undefined ? String(params.expectedNumber)
                : params.expectedValue !== undefined ? show(params.expectedValue)
                : undefined;
            // What the page had is `received.value`; an element that is not there comes as the
            // error `Error: element(s) not found`, already prefixed, like any other.
            const missing = result.received === undefined && result.errorMessage === NOT_FOUND;
            const extra = [];
            if (result.errorMessage && !missing) extra.push(result.errorMessage);
            if (result.timedOut) extra.push(`Timeout: ${timeout}ms`);
            if (result.log && result.log.length) extra.push("", "Call log:", ...result.log.map((l) => `  - ${l}`));
            const received = missing ? "<element(s) not found>" : result.received === undefined || result.received.value === undefined ? undefined : show(result.received.value);
            throw this._error(matcher, expected, received, extra);
        }

        // ---- locator assertions ----
        toBeAttached(options = {}) { return this._web("toBeAttached", "locator", options.attached === false ? "to.be.detached" : "to.be.attached", {}, options); }
        toBeChecked(options = {}) {
            const expectedValue = {};
            if (options.checked !== undefined) expectedValue.checked = options.checked;
            if (options.indeterminate !== undefined) expectedValue.indeterminate = options.indeterminate;
            return this._web("toBeChecked", "locator", "to.be.checked", { expectedValue }, options);
        }
        toBeDisabled(options = {}) { return this._web("toBeDisabled", "locator", "to.be.disabled", {}, options); }
        toBeEditable(options = {}) { return this._web("toBeEditable", "locator", options.editable === false ? "to.be.readonly" : "to.be.editable", {}, options); }
        toBeEmpty(options = {}) { return this._web("toBeEmpty", "locator", "to.be.empty", {}, options); }
        toBeEnabled(options = {}) { return this._web("toBeEnabled", "locator", options.enabled === false ? "to.be.disabled" : "to.be.enabled", {}, options); }
        toBeFocused(options = {}) { return this._web("toBeFocused", "locator", "to.be.focused", {}, options); }
        toBeHidden(options = {}) { return this._web("toBeHidden", "locator", "to.be.hidden", {}, options); }
        toBeVisible(options = {}) { return this._web("toBeVisible", "locator", options.visible === false ? "to.be.hidden" : "to.be.visible", {}, options); }
        toBeInViewport(options = {}) { return this._web("toBeInViewport", "locator", "to.be.in.viewport", { expectedNumber: options.ratio }, options); }
        toContainText(expected, options = {}) {
            const values = texts(expected, { matchSubstring: true, normalizeWhiteSpace: true, ignoreCase: options.ignoreCase });
            return this._web("toContainText", "locator", Array.isArray(expected) ? "to.contain.text.array" : "to.have.text", { expectedText: values, useInnerText: options.useInnerText }, options);
        }
        toHaveText(expected, options = {}) {
            const values = texts(expected, { normalizeWhiteSpace: true, ignoreCase: options.ignoreCase });
            return this._web("toHaveText", "locator", Array.isArray(expected) ? "to.have.text.array" : "to.have.text", { expectedText: values, useInnerText: options.useInnerText }, options);
        }
        toHaveAttribute(name, expected, options) {
            if (expected !== undefined && typeof expected === "object" && !isRegExp(expected)) { options = expected; expected = undefined; }
            options = options || {};
            if (expected === undefined) return this._web("toHaveAttribute", "locator", "to.have.attribute", { expressionArg: name }, options);
            return this._web("toHaveAttribute", "locator", "to.have.attribute.value", { expressionArg: name, expectedText: texts(expected, { ignoreCase: options.ignoreCase }) }, options);
        }
        toHaveClass(expected, options = {}) {
            return this._web("toHaveClass", "locator", Array.isArray(expected) ? "to.have.class.array" : "to.have.class", { expectedText: texts(expected, {}) }, options);
        }
        toContainClass(expected, options = {}) {
            return this._web("toContainClass", "locator", Array.isArray(expected) ? "to.contain.class.array" : "to.contain.class", { expectedText: texts(expected, {}) }, options);
        }
        toHaveCount(count, options = {}) { return this._web("toHaveCount", "locator", "to.have.count", { expectedNumber: count }, options); }
        toHaveCSS(name, expected, options = {}) { return this._web("toHaveCSS", "locator", "to.have.css", { expressionArg: name, expectedText: texts(expected, {}) }, options); }
        toHaveId(expected, options = {}) { return this._web("toHaveId", "locator", "to.have.id", { expectedText: texts(expected, {}) }, options); }
        toHaveJSProperty(name, expected, options = {}) { return this._web("toHaveJSProperty", "locator", "to.have.property", { expressionArg: name, expectedValue: expected }, options); }
        toHaveRole(role, options = {}) { return this._web("toHaveRole", "locator", "to.have.role", { expectedText: texts(role, {}) }, options); }
        toHaveAccessibleName(expected, options = {}) { return this._web("toHaveAccessibleName", "locator", "to.have.accessible.name", { expectedText: texts(expected, { normalizeWhiteSpace: true, ignoreCase: options.ignoreCase }) }, options); }
        toHaveAccessibleDescription(expected, options = {}) { return this._web("toHaveAccessibleDescription", "locator", "to.have.accessible.description", { expectedText: texts(expected, { normalizeWhiteSpace: true, ignoreCase: options.ignoreCase }) }, options); }
        toHaveAccessibleErrorMessage(expected, options = {}) { return this._web("toHaveAccessibleErrorMessage", "locator", "to.have.accessible.error.message", { expectedText: texts(expected, { normalizeWhiteSpace: true, ignoreCase: options.ignoreCase }) }, options); }
        toHaveValue(expected, options = {}) { return this._web("toHaveValue", "locator", "to.have.value", { expectedText: texts(expected, {}) }, options); }
        toHaveValues(expected, options = {}) { return this._web("toHaveValues", "locator", "to.have.values", { expectedText: texts(expected, {}) }, options); }

        // ---- page assertions ----
        toHaveTitle(expected, options = {}) {
            return this._web("toHaveTitle", "page", "to.have.title", { expectedText: texts(expected, { normalizeWhiteSpace: true }) }, options);
        }
        async toHaveURL(expected, options = {}) {
            if (typeof expected === "function") throw this._error("toHaveURL", undefined, undefined, ["toHaveURL() with a predicate: check page.url() yourself"]);
            const page = this._wrap ? await this._wrap(this._subject) : this._subject;
            // A relative URL is resolved against the context's baseURL, as Playwright does.
            if (typeof expected === "string" && isPage(page)) {
                const base = page.context && page.context()._options?.baseURL;
                if (base) try { expected = new URL(expected, base).toString(); } catch (_) {}
            }
            const assertions = new Assertions(page, this._message, this._timeout, this._negated);
            return assertions._web("toHaveURL", "page", "to.have.url", { expectedText: texts(expected, { ignoreCase: options.ignoreCase }) }, options);
        }

        // ---- a response: Playwright's API client or bt's own ----
        toBeOK() {
            return this._check("toBeOK", (r) => {
                if (!isResponse(r)) throw this._error("toBeOK", undefined, undefined, [`toBeOK() needs a response, got ${show(r)}`]);
                return typeof r.ok === "function" ? r.ok() : r.ok;
            }, () => "a status from 200 to 299", (r) => (isResponse(r) ? String(typeof r.status === "function" ? r.status() : r.status) : show(r)));
        }

        // ---- any value ----
        toBe(expected) { return this._check("toBe", (v) => Object.is(v, expected), () => show(expected)); }
        toEqual(expected) { return this._check("toEqual", (v) => equals(v, expected, false), () => show(expected)); }
        toStrictEqual(expected) { return this._check("toStrictEqual", (v) => equals(v, expected, true), () => show(expected)); }
        toMatchObject(expected) { return this._check("toMatchObject", (v) => matchesObject(v, expected), () => show(expected)); }
        toBeTruthy() { return this._check("toBeTruthy", (v) => !!v, () => "truthy"); }
        toBeFalsy() { return this._check("toBeFalsy", (v) => !v, () => "falsy"); }
        toBeNull() { return this._check("toBeNull", (v) => v === null, () => "null"); }
        toBeUndefined() { return this._check("toBeUndefined", (v) => v === undefined, () => "undefined"); }
        toBeDefined() { return this._check("toBeDefined", (v) => v !== undefined, () => "defined"); }
        toBeNaN() { return this._check("toBeNaN", (v) => Number.isNaN(v), () => "NaN"); }
        toBeGreaterThan(n) { return this._check("toBeGreaterThan", (v) => v > n, () => `> ${show(n)}`); }
        toBeGreaterThanOrEqual(n) { return this._check("toBeGreaterThanOrEqual", (v) => v >= n, () => `>= ${show(n)}`); }
        toBeLessThan(n) { return this._check("toBeLessThan", (v) => v < n, () => `< ${show(n)}`); }
        toBeLessThanOrEqual(n) { return this._check("toBeLessThanOrEqual", (v) => v <= n, () => `<= ${show(n)}`); }
        toBeCloseTo(n, digits = 2) {
            return this._check("toBeCloseTo", (v) => (v === Infinity && n === Infinity) || (v === -Infinity && n === -Infinity) || Math.abs(n - v) < Math.pow(10, -digits) / 2, () => `${show(n)} (to ${digits} digits)`);
        }
        toBeInstanceOf(type) { return this._check("toBeInstanceOf", (v) => v instanceof type, () => `an instance of ${type && type.name}`, (v) => (v === null || v === undefined ? show(v) : `an instance of ${v.constructor && v.constructor.name}`)); }
        toContain(item) {
            return this._check("toContain", (v) => {
                if (typeof v === "string") return v.includes(String(item));
                if (v !== null && v !== undefined && typeof v[Symbol.iterator] === "function") return [...v].includes(item);
                return false;
            }, () => `to contain ${show(item)}`);
        }
        toContainEqual(item) {
            return this._check("toContainEqual", (v) => v !== null && v !== undefined && typeof v[Symbol.iterator] === "function" && [...v].some((x) => equals(x, item, false)), () => `to contain ${show(item)}`);
        }
        toHaveLength(n) { return this._check("toHaveLength", (v) => v !== null && v !== undefined && v.length === n, () => `length ${n}`, (v) => (v === null || v === undefined ? show(v) : `length ${v.length}`)); }
        toHaveProperty(name, ...value) {
            const keys = path(name);
            const get = (v) => {
                let at = v;
                for (const k of keys) {
                    if (at === null || at === undefined || !(Object(at) === at ? k in at : k in Object(at))) return { found: false };
                    at = at[k];
                }
                return { found: true, value: at };
            };
            return this._check("toHaveProperty", (v) => {
                const got = get(v);
                return got.found && (value.length === 0 || equals(got.value, value[0], false));
            }, () => (value.length ? `${keys.join(".")}: ${show(value[0])}` : `a property ${keys.join(".")}`));
        }
        toMatch(expected) {
            return this._check("toMatch", (v) => typeof v === "string" && (isRegExp(expected) ? new RegExp(expected.source, expected.flags).test(v) : v.includes(expected)), () => show(expected));
        }
        toThrow(expected) {
            return this._check("toThrow", (v) => {
                let thrown;
                if (this._wrap) thrown = v; // `rejects`: the rejection is the error.
                else {
                    if (typeof v !== "function") return false;
                    try { v(); return false; } catch (e) { thrown = e; }
                }
                if (expected === undefined) return true;
                const message = thrown && typeof thrown === "object" && "message" in thrown ? String(thrown.message) : String(thrown);
                if (typeof expected === "string") return message.includes(expected);
                if (isRegExp(expected)) return expected.test(message);
                if (typeof expected === "function") return thrown instanceof expected;
                // An error object: the thrown error's message is its message, as in Playwright.
                if (expected instanceof Error) return message === expected.message;
                return equals(thrown, expected, false);
            }, () => (expected === undefined ? "to throw" : `to throw ${show(expected)}`), () => "");
        }
        toThrowError(expected) { return this.toThrow(expected); }

        // Not in bt.
        toHaveScreenshot() { throw this._error("toHaveScreenshot", undefined, undefined, ["Screenshot comparisons are not available in bt"]); }
        toMatchSnapshot() { throw this._error("toMatchSnapshot", undefined, undefined, ["Snapshot comparisons are not available in bt"]); }
        toMatchAriaSnapshot() { throw this._error("toMatchAriaSnapshot", undefined, undefined, ["ARIA snapshot comparisons are not available in bt"]); }
        toPass() { throw this._error("toPass", undefined, undefined, ["expect(...).toPass() is not available in bt: retry the block with vu.retry"]); }
    }

    const make = (defaults) => {
        const expect = (subject, message) => {
            const text = typeof message === "string" ? message : message && typeof message === "object" ? message.message : undefined;
            return new Assertions(subject, text, defaults.timeout, false, undefined);
        };
        // A soft assertion fails like any other: bt has no soft assertions.
        expect.soft = expect;
        expect.configure = (options = {}) => make({ ...defaults, ...(options.timeout !== undefined ? { timeout: options.timeout } : {}) });
        expect.poll = () => { throw new Error("expect.poll is not available in bt: poll in a loop with page.waitForTimeout() between tries"); };
        return Object.freeze(expect);
    };
    return make({ timeout: DEFAULT_TIMEOUT });
})();
