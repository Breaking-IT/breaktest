//! Playwright's `expect` as the `breaktest` module gives it (`src/typescript/expect.js`): what each
//! web-first assertion sends to the browser, checked against a stand-in locator and page that
//! record it, and the assertions on plain values, run in Node.

const EXPECT: &str = include_str!("../src/typescript/expect.js");

/// Runs `script` after `expect.js` in Node; it prints `ok` when every check passed.
fn node(script: &str) {
    let output = std::process::Command::new("node")
        .arg("-e")
        .arg(format!(
            "{EXPECT}\nconst expect = __btExpect;\n(async () => {{\n{STANDINS}\n{script}\n}})().then(() => console.log('ok'), (e) => {{ console.error(e && e.stack || e); process.exit(1); }});"
        ))
        .output()
        .expect("node runs");
    assert!(
        output.status.success() && String::from_utf8_lossy(&output.stdout).trim() == "ok",
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

/// A locator and a page that answer `_expect` with `answer` and keep what they were sent.
const STANDINS: &str = r#"
const assert = require('node:assert/strict');
const sent = [];
// The browser answers whether the expression matched: what the assertion wants, by default.
const holds = (_, options) => ({ matches: !options.isNot });
let answer = holds;
const locator = (selector) => ({
  _expect: async (expression, options) => { sent.push({ on: selector, expression, ...options }); return typeof answer === 'function' ? answer(expression, options) : answer; },
  locator() {}, waitFor() {}, toString: () => selector,
});
const frame = { _expect: async (expression, options) => { sent.push({ on: 'frame', expression, ...options }); return typeof answer === 'function' ? answer(expression, options) : answer; } };
const page = { mainFrame: () => frame, goto() {}, context: () => ({ _options: { baseURL: 'https://shop.example.test/app/' } }) };
const last = () => sent[sent.length - 1];
const fails = async (promise, ...parts) => {
  try { await promise; } catch (e) { for (const p of parts) assert.ok(e.message.includes(p), `${JSON.stringify(p)} in ${e.message}`); return; }
  assert.fail('expected a failure');
};
"#;

#[test]
fn web_first_assertions_send_what_playwright_sends() {
    node(
        r#"
const todos = locator("getByTestId('todo-title')");
await expect(todos).toHaveText(['Buy milk', /tests/i]);
assert.deepEqual(last(), { on: "getByTestId('todo-title')", expression: 'to.have.text.array', expectedText: [{ string: 'Buy milk', normalizeWhiteSpace: true, ignoreCase: undefined }, { regexSource: 'tests', regexFlags: 'i', normalizeWhiteSpace: true, ignoreCase: undefined }], useInnerText: undefined, isNot: false, timeout: 5000 });
await expect(todos).toContainText('milk', { timeout: 100 });
assert.equal(last().expression, 'to.have.text');
assert.deepEqual(last().expectedText, [{ string: 'milk', matchSubstring: true, normalizeWhiteSpace: true, ignoreCase: undefined }]);
assert.equal(last().timeout, 100);
await expect(todos).not.toBeVisible();
assert.deepEqual([last().expression, last().isNot], ['to.be.visible', true]);
await expect(todos).toBeVisible({ visible: false });
assert.equal(last().expression, 'to.be.hidden');
await expect(todos).toHaveCount(2);
assert.deepEqual([last().expression, last().expectedNumber], ['to.have.count', 2]);
await expect(todos).toBeChecked({ checked: false });
assert.deepEqual([last().expression, last().expectedValue], ['to.be.checked', { checked: false }]);
await expect(todos).toHaveAttribute('href');
assert.deepEqual([last().expression, last().expressionArg], ['to.have.attribute', 'href']);
await expect(todos).toHaveAttribute('href', /cart/);
assert.equal(last().expression, 'to.have.attribute.value');
await expect.configure({ timeout: 250 })(todos).toHaveValue('42');
assert.deepEqual([last().expression, last().timeout], ['to.have.value', 250]);
// A page: its title and URL, a relative URL against the context's baseURL.
await expect(page).toHaveTitle(/Shop/);
assert.deepEqual([last().on, last().expression, last().expectedText[0].regexSource], ['frame', 'to.have.title', 'Shop']);
await expect(page).toHaveURL('secure');
assert.equal(last().expectedText[0].string, 'https://shop.example.test/app/secure');
// A failure says what was expected and what the page had.
answer = { matches: false, received: { value: ['Buy milk'] }, timedOut: true, log: ['waiting for getByTestId(\'todo-title\')'] };
await fails(expect(todos, 'two todos').toHaveText(['Buy milk', 'Write tests']), 'two todos', "expect(locator).toHaveText() failed", "Locator:  getByTestId('todo-title')", 'Expected: ["Buy milk","Write tests"]', 'Received: ["Buy milk"]', 'Timeout: 5000ms', 'Call log:');
// No such element: said as what was received, not as an error.
answer = { matches: false, timedOut: true, errorMessage: 'Error: element(s) not found' };
try { await expect(todos).toBeVisible(); assert.fail('expected a failure'); } catch (e) {
  assert.ok(e.message.includes('Received: <element(s) not found>') && !e.message.includes('Error: element'), e.message);
}
// Another error is shown as it comes.
answer = { matches: false, errorMessage: 'Error: strict mode violation' };
await fails(expect(todos).toBeVisible(), '\nError: strict mode violation');
// `not` fails when it matches.
answer = { matches: true };
await fails(expect(todos).not.toBeVisible(), 'expect(locator).not.toBeVisible() failed');
// A web-first assertion on something else says so.
await fails(expect('text').toBeVisible(), 'needs a locator');
"#,
    );
}

#[test]
fn assertions_on_values_check_once() {
    node(
        r#"
expect(1 + 1).toBe(2);
expect({ a: 1, b: undefined }).toEqual({ a: 1 });
assert.throws(() => expect({ a: 1, b: undefined }).toStrictEqual({ a: 1 }), /toStrictEqual/);
expect([1, { x: [2] }]).toEqual([1, { x: [2] }]);
expect({ a: 1, b: { c: 2, d: 3 } }).toMatchObject({ b: { c: 2 } });
expect('Order placed').toContain('placed');
expect([1, 2, 3]).toContain(2);
expect([{ id: 1 }]).toContainEqual({ id: 1 });
expect('abc').toHaveLength(3);
expect({ user: { name: 'alice' } }).toHaveProperty('user.name', 'alice');
expect('ORD-123').toMatch(/ORD-\d+/);
expect(0.1 + 0.2).toBeCloseTo(0.3);
expect(5).toBeGreaterThan(3);
expect(NaN).not.toBeGreaterThan(3);
expect(null).toBeNull();
expect(undefined).not.toBeDefined();
expect(() => { throw new Error('boom'); }).toThrow(/boom/);
expect({ ok: true, status: 200 }).toBeOK();
expect({ ok: () => true, status: () => 200 }).toBeOK();
await expect(Promise.resolve(3)).resolves.toBe(3);
await expect(Promise.reject(new Error('no'))).rejects.toThrow('no');
assert.throws(() => expect({ ok: false, status: 503 }).toBeOK(), /Received: 503/);
assert.throws(() => expect('a', 'the label').toBe('b'), (e) => e.message.startsWith('the label\n\nexpect(received).toBe() failed') && e.message.includes('Expected: "b"') && e.message.includes('Received: "a"'));
assert.throws(() => expect(1).not.toBe(1), /Expected: not 1/);
// Errors: their messages count, though they are not enumerable.
expect(() => { throw new Error('actual'); }).toThrow(new Error('actual'));
assert.throws(() => expect(() => { throw new Error('actual'); }).toThrow(new Error('expected')), /toThrow/);
await assert.rejects(expect(Promise.reject(new Error('actual'))).rejects.toThrow(new Error('expected')), /toThrow/);
expect(new Error('same')).toEqual(new Error('same'));
assert.throws(() => expect(new Error('actual')).toEqual(new Error('expected')), /toEqual/);
assert.throws(() => expect({ e: new Error('actual') }).toEqual({ e: new Error('expected') }), /toEqual/);
assert.throws(() => expect(new TypeError('same')).toStrictEqual(new Error('same')), /toStrictEqual/);
assert.throws(() => expect(new Error('x')).toEqual({ message: 'x' }), /toEqual/);
// A soft assertion fails like any other.
assert.throws(() => expect.soft(1).toBe(2), /toBe/);
assert.throws(() => expect.poll(() => 1), /not available in bt/);
"#,
    );
}
