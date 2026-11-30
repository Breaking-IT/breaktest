// Playwright's `expect`, as the "breaktest" module gives it (`import { expect } from "breaktest"`).
// Web-first assertions on a locator or a page are Playwright's own: the browser retries each until
// it holds or its timeout ends. Assertions on any other value check once. A failure throws, which
// fails the transaction.
declare module "breaktest" {
    /** How long a web-first assertion retries. */
    export interface ExpectRetry {
        /** Milliseconds; default 5000, or what `expect.configure` set. */
        timeout?: number;
    }
    /** Options of the text assertions. */
    export interface ExpectTextOptions extends ExpectCaseOptions {
        /** Match `innerText` (what is shown) instead of `textContent`. */
        useInnerText?: boolean;
    }
    /** Options of an assertion that also matches text regardless of case. */
    export interface ExpectCaseOptions extends ExpectRetry {
        /** Match regardless of case (a regular expression gets the `i` flag). */
        ignoreCase?: boolean;
    }
    /** Options of `toBeAttached`. */
    export interface ExpectAttachedOptions extends ExpectRetry {
        /** `false`: the element is not in the page. */
        attached?: boolean;
    }
    /** Options of `toBeChecked`. */
    export interface ExpectCheckedOptions extends ExpectRetry {
        /** `false`: unchecked. */
        checked?: boolean;
        /** The checkbox is in the mixed state. */
        indeterminate?: boolean;
    }
    /** Options of `toBeEditable`. */
    export interface ExpectEditableOptions extends ExpectRetry {
        /** `false`: read-only. */
        editable?: boolean;
    }
    /** Options of `toBeEnabled`. */
    export interface ExpectEnabledOptions extends ExpectRetry {
        /** `false`: disabled. */
        enabled?: boolean;
    }
    /** Options of `toBeVisible`. */
    export interface ExpectVisibleOptions extends ExpectRetry {
        /** `false`: hidden. */
        visible?: boolean;
    }
    /** Options of `toBeInViewport`. */
    export interface ExpectViewportOptions extends ExpectRetry {
        /** The part of the element that must be in the viewport, from 0 to 1 (any part by default). */
        ratio?: number;
    }
    /** Playwright's assertions on a locator, retried in the browser until they hold or their
     * timeout ends. Text is whitespace-normalised; an array has one entry per element, in order. */
    export interface LocatorAssertions {
        /** The opposite assertion: it holds when the one after `not` does not. */
        readonly not: LocatorAssertions;
        /** The element is in the page (`attached: false`: it is not). */
        toBeAttached(options?: ExpectAttachedOptions): Promise<void>;
        /** A checkbox or radio is checked (`checked: false`: unchecked; `indeterminate`). */
        toBeChecked(options?: ExpectCheckedOptions): Promise<void>;
        /** The element is disabled. */
        toBeDisabled(options?: ExpectRetry): Promise<void>;
        /** The element is editable (`editable: false`: read-only). */
        toBeEditable(options?: ExpectEditableOptions): Promise<void>;
        /** An input has no value, or another element no text. */
        toBeEmpty(options?: ExpectRetry): Promise<void>;
        /** The element is enabled (`enabled: false`: disabled). */
        toBeEnabled(options?: ExpectEnabledOptions): Promise<void>;
        /** The element has the focus. */
        toBeFocused(options?: ExpectRetry): Promise<void>;
        /** The element is hidden or not in the page. */
        toBeHidden(options?: ExpectRetry): Promise<void>;
        /** The element is visible (`visible: false`: hidden). */
        toBeVisible(options?: ExpectVisibleOptions): Promise<void>;
        /** The element is in the viewport, at least `ratio` of it (any part by default). */
        toBeInViewport(options?: ExpectViewportOptions): Promise<void>;
        /** The element's text contains `expected`; an array: each element's text contains its entry.
         * @example await expect(page.getByTestId("total")).toContainText("$42.00"); */
        toContainText(expected: string | RegExp | ReadonlyArray<string | RegExp>, options?: ExpectTextOptions): Promise<void>;
        /** The element's whole text is `expected`; an array: the text of each element, in order.
         * @example await expect(page.getByTestId("todo-title")).toHaveText(["Buy milk", "Write tests"]); */
        toHaveText(expected: string | RegExp | ReadonlyArray<string | RegExp>, options?: ExpectTextOptions): Promise<void>;
        /** The element has the attribute `name`, with `value` when given. */
        toHaveAttribute(name: string, value?: string | RegExp, options?: ExpectCaseOptions): Promise<void>;
        /** The element's class attribute is `expected`; an array: one per element. */
        toHaveClass(expected: string | RegExp | ReadonlyArray<string | RegExp>, options?: ExpectRetry): Promise<void>;
        /** The element has these classes (among others); an array: one entry per element. */
        toContainClass(expected: string | ReadonlyArray<string>, options?: ExpectRetry): Promise<void>;
        /** The locator matches `count` elements. */
        toHaveCount(count: number, options?: ExpectRetry): Promise<void>;
        /** The element's computed CSS property `name` is `value`. */
        toHaveCSS(name: string, value: string | RegExp, options?: ExpectRetry): Promise<void>;
        /** The element's id is `id`. */
        toHaveId(id: string | RegExp, options?: ExpectRetry): Promise<void>;
        /** The element's JavaScript property `name` equals `value`. */
        toHaveJSProperty(name: string, value: unknown, options?: ExpectRetry): Promise<void>;
        /** The element's ARIA role is `role`. */
        toHaveRole(role: string, options?: ExpectRetry): Promise<void>;
        /** The element's accessible name. */
        toHaveAccessibleName(name: string | RegExp, options?: ExpectCaseOptions): Promise<void>;
        /** The element's accessible description. */
        toHaveAccessibleDescription(description: string | RegExp, options?: ExpectCaseOptions): Promise<void>;
        /** The element's accessible error message. */
        toHaveAccessibleErrorMessage(message: string | RegExp, options?: ExpectCaseOptions): Promise<void>;
        /** An input's (or select's) value is `value`. */
        toHaveValue(value: string | RegExp, options?: ExpectRetry): Promise<void>;
        /** A multiple select has exactly these options selected. */
        toHaveValues(values: ReadonlyArray<string | RegExp>, options?: ExpectRetry): Promise<void>;
    }
    /** Playwright's assertions on a page, retried until they hold or their timeout ends. */
    export interface PageAssertions {
        /** The opposite assertion: it holds when the one after `not` does not. */
        readonly not: PageAssertions;
        /** The page's title (whitespace-normalised). */
        toHaveTitle(title: string | RegExp, options?: ExpectRetry): Promise<void>;
        /** The page's URL; a relative one is resolved against the context's `baseURL`.
         * @example await expect(page).toHaveURL(/\/account/); */
        toHaveURL(url: string | RegExp, options?: ExpectCaseOptions): Promise<void>;
    }
    /** Assertions on a value, checked once. `R` is `void`, or a promise after `resolves`/`rejects`. */
    export interface ValueAssertions<R = void> {
        /** The opposite assertion: it holds when the one after `not` does not. */
        readonly not: ValueAssertions<R>;
        /** The value the promise resolves to. */
        readonly resolves: ValueAssertions<Promise<void>>;
        /** The error the promise rejects with. */
        readonly rejects: ValueAssertions<Promise<void>>;
        /** A response with a status from 200 to 299: Playwright's API client's or bt's own. */
        toBeOK(): R;
        /** The same value (`Object.is`). */
        toBe(expected: unknown): R;
        /** Equal by value, recursively; properties that are undefined do not count. */
        toEqual(expected: unknown): R;
        /** Equal by value, types and undefined properties included. */
        toStrictEqual(expected: unknown): R;
        /** The object has at least these properties, with these values. */
        toMatchObject(expected: object): R;
        /** The value is truthy. */
        toBeTruthy(): R;
        /** The value is falsy. */
        toBeFalsy(): R;
        /** The value is `null`. */
        toBeNull(): R;
        /** The value is `undefined`. */
        toBeUndefined(): R;
        /** The value is not `undefined`. */
        toBeDefined(): R;
        /** The value is `NaN`. */
        toBeNaN(): R;
        /** The value is greater than `n`. */
        toBeGreaterThan(n: number | bigint): R;
        /** The value is greater than or equal to `n`. */
        toBeGreaterThanOrEqual(n: number | bigint): R;
        /** The value is less than `n`. */
        toBeLessThan(n: number | bigint): R;
        /** The value is less than or equal to `n`. */
        toBeLessThanOrEqual(n: number | bigint): R;
        /** The number is `n` to `digits` decimals (default 2). */
        toBeCloseTo(n: number, digits?: number): R;
        /** The value is an instance of `type`. */
        toBeInstanceOf(type: Function): R;
        /** A string contains the text, or an array or iterable the item (`===`). */
        toContain(item: unknown): R;
        /** An array or iterable has an item equal (`toEqual`) to `item`. */
        toContainEqual(item: unknown): R;
        /** The value's `length` is `length`. */
        toHaveLength(length: number): R;
        /** The object has the property at `path` (`"a.b"` or `["a", "b"]`), equal to `value` when given. */
        toHaveProperty(path: string | ReadonlyArray<string>, value?: unknown): R;
        /** A string matches the regular expression, or contains the text. */
        toMatch(expected: string | RegExp): R;
        /** The function throws (after `rejects`: the promise rejects), with this message, type or error. */
        toThrow(expected?: string | RegExp | Function | Error): R;
        /** The same as `toThrow`. */
        toThrowError(expected?: string | RegExp | Function | Error): R;
    }
    /** Playwright's `expect`: what it returns depends on what it asserts on. */
    export interface Expect {
        /** Assertions on a locator, retried in the browser. */
        (subject: Playwright.Locator, message?: string): LocatorAssertions;
        /** Assertions on a page, retried in the browser. */
        (subject: Playwright.Page, message?: string): PageAssertions;
        /** Assertions on a value, checked once. */
        (subject: unknown, message?: string): ValueAssertions;
        /** The same assertions: bt has no soft assertions, so a failure fails the transaction. */
        readonly soft: Expect;
        /** An `expect` whose web-first assertions retry for `timeout` milliseconds. */
        configure(options: ExpectRetry): Expect;
    }
    /** Playwright's `expect`. A failed assertion throws with what was expected and what was
     * found, which fails its transaction (`onError` decides what follows).
     * @example await expect(page.getByRole("heading", { name: "Your account" })).toBeVisible();
     * @example await expect(page.getByTestId("todo-title")).toHaveText(["Buy milk", "Write tests"]);
     * @example await expect(page).toHaveURL(/\/account/);
     * @example expect(response.status).toBe(200);
     */
    export const expect: Expect;
}
