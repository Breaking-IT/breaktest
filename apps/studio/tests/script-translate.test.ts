import test from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {applyTranslation, findMarkers, indentLines, scriptOfNote, translationJob, type TranslationReply} from '../src/lib/script-translate.ts';
import {typescriptOutline} from '../src/lib/typescript-plan.ts';

// What `bt import-jmx` writes for crates/bt-import/tests/fixtures/untranslated.jmx (a test in
// bt-import keeps the two the same).
const IMPORTED = readFileSync(new URL('./fixtures/untranslated.config.ts', import.meta.url), 'utf8');
const SAMPLER = 'scripts/compute_totals-1e85b1be.groovy';
const PRE = 'scripts/sign-91305e1d.groovy';
const POST = 'scripts/keep_token-46ba23e7.groovy';
const reply = (parts: Partial<TranslationReply>): TranslationReply => ({statements: '', after: '', requestOptions: '', notes: '', ...parts});
const job = (text: string, script: string) => translationJob(text, findMarkers(text).find((m) => m.script === script)!);
/** The text with `from`..`to` (exclusive) taken out: what an edit must leave unchanged. */
const without = (text: string, from: string, to: string) => text.slice(0, text.indexOf(from)) + text.slice(text.indexOf(to, text.indexOf(from)));

test('the markers of the imported file are found by their script, with kind and step', () => {
  const markers = findMarkers(IMPORTED);
  assert.deepEqual(markers.map((m) => [m.script, m.kind, m.element, m.name, m.language, m.lines, m.intact]), [
    [PRE, 'preProcessor', 'JSR223 pre-processor', 'Sign', 'groovy', 2, true],
    [POST, 'postProcessor', 'JSR223 post-processor', 'Keep token', 'groovy', 1, true],
    [SAMPLER, 'sampler', 'JSR223 sampler', 'Compute totals', 'groovy', 4, true],
  ]);
  const lines = IMPORTED.split('\n');
  const [pre, post, sampler] = markers;
  // Pre- and post-processor point at the request below both comments; the sampler at its transaction.
  assert.match(lines[pre.targetLine - 1], /await vu\.post\("\/login"/);
  assert.equal(post.targetLine, pre.targetLine);
  assert.match(lines[sampler.targetLine - 1], /await vu\.transaction\("Compute totals"/);
  assert.equal(sampler.block.split('\n').length, 4);
  assert.ok(sampler.block.endsWith('}).catch((error: unknown) => vu.log.warn(String(error)));'));
  // Report entries name the same files.
  assert.equal(scriptOfNote('translate the JSR223 sampler "Compute totals" (groovy, 4 lines) from scripts/compute_totals-1e85b1be.groovy; until then it fails here'), SAMPLER);
  assert.equal(scriptOfNote('translate the JSR223 post-processor "Keep token" (groovy, 1 line) from scripts/keep_token-46ba23e7.groovy; it ran after'), POST);
  assert.equal(scriptOfNote('ConstantTimer "Old think", disabled'), null);
});

test('what is sent for a marker: the block, the request around it and where it stands', () => {
  const pre = job(IMPORTED, PRE);
  assert.equal(pre.kind, 'preProcessor');
  assert.ok(pre.target.startsWith('await vu.post("/login", {\n') && pre.target.endsWith('});'), pre.target);
  assert.equal(pre.location, 'flow "Users" / transaction "Sign in"');
  assert.ok(pre.marker.startsWith('        // TODO(bt import): translate the JSR223 pre-processor "Sign"'));
  const sampler = job(IMPORTED, SAMPLER);
  assert.equal(sampler.target, '');
  assert.equal(sampler.location, 'flow "Users"');
});

test('a sampler: its marker block is replaced in place, the rest of the file stays byte for byte', () => {
  const code = 'await vu.transaction("Compute totals", async () => {\n    let total = 0;\n    for (let i = 1; i <= 3; i++) total += i;\n    vu.vars.total = String(total);\n});';
  const next = applyTranslation(IMPORTED, job(IMPORTED, SAMPLER), reply({statements: code}), 'Codex');
  const marker = findMarkers(IMPORTED).find((m) => m.script === SAMPLER)!;
  assert.equal(next.slice(0, marker.start), IMPORTED.slice(0, marker.start));
  assert.equal(next.slice(next.length - (IMPORTED.length - marker.end)), IMPORTED.slice(marker.end));
  assert.equal(next.slice(marker.start, next.length - (IMPORTED.length - marker.end)),
    '    // Translated from scripts/compute_totals-1e85b1be.groovy by Codex — review\n' +
    '    await vu.transaction("Compute totals", async () => {\n        let total = 0;\n        for (let i = 1; i <= 3; i++) total += i;\n        vu.vars.total = String(total);\n    });');
  assert.equal(typescriptOutline(next).diagnostics.length, 0);
  assert.ok(!next.includes('not translated: the JSR223 sampler'));
  assert.equal(findMarkers(next).length, 2, 'the other markers stay');
});

test('a pre-processor: statements before its request, and options it changed merged into the request', () => {
  const next = applyTranslation(IMPORTED, job(IMPORTED, PRE), reply({
    statements: '// REVIEW(bt translate): JMeter hashed with md5; the API has no hash function\nvu.vars.signature = String(Date.now());',
    requestOptions: '{ headers: { "x-signature": vu.vars.signature } }',
  }), 'Claude Code');
  assert.ok(next.includes(
    '        // Translated from scripts/sign-91305e1d.groovy by Claude Code — review\n' +
    '        // REVIEW(bt translate): JMeter hashed with md5; the API has no hash function\n' +
    '        vu.vars.signature = String(Date.now());\n' +
    '        // TODO(bt import): translate the JSR223 post-processor "Keep token"'), next);
  assert.ok(next.includes('            followRedirects: false,\n            headers: { "x-signature": vu.vars.signature },\n        });'), next);
  assert.equal(typescriptOutline(next).diagnostics.length, 0);
  // Outside the marker line and the request's options, nothing changed.
  const start = IMPORTED.indexOf('        // TODO(bt import): translate the JSR223 pre-processor');
  assert.equal(next.slice(0, start), IMPORTED.slice(0, start));
  const tail = IMPORTED.slice(IMPORTED.indexOf('        });\n    });\n    await vu.sleep'));
  assert.ok(next.endsWith(tail));
});

test('a post-processor: an after hook on its request, with the options it needs', () => {
  const next = applyTranslation(IMPORTED, job(IMPORTED, POST), reply({
    after: 'const found = /x-token: (\\w+)/.exec(`x-token: ${response.header("x-token") ?? ""}`);\nif (found) vu.vars.token = found[1];',
    requestOptions: '{ report: "always" }',
  }), 'Codex');
  assert.ok(next.includes('        // Translated from scripts/keep_token-46ba23e7.groovy by Codex — review\n        await vu.post("/login", {'), next);
  assert.ok(next.includes(
    '            followRedirects: false,\n' +
    '            report: "always",\n' +
    '            after(response, sample) {\n' +
    '                const found = /x-token: (\\w+)/.exec(`x-token: ${response.header("x-token") ?? ""}`);\n' +
    '                if (found) vu.vars.token = found[1];\n' +
    '            },\n' +
    '        });'), next);
  assert.equal(typescriptOutline(next).diagnostics.length, 0);
  // The pre-processor's marker above it is untouched, and can be translated after this one.
  const both = applyTranslation(next, job(next, PRE), reply({statements: 'vu.vars.signature = "1";'}), 'Codex');
  assert.equal(findMarkers(both).map((m) => m.script).join(), SAMPLER);
  assert.equal(typescriptOutline(both).diagnostics.length, 0);
});

test('a one-line request gets its options written one a line; an existing hook is appended to', () => {
  const text = 'export const f = flow({ name: "F" }, async (vu) => {\n    // TODO(bt import): translate the JSR223 assertion "Ok" (groovy, 1 line) from scripts/ok-1.groovy; it checked this request\'s response in JMeter: fail it with `sample.fail` in `after`\n    // TODO(bt import): translate the BeanShell post-processor "Log" (beanshell, 1 line) from scripts/log-2.bsh; it ran after this request in JMeter: write it in `after(response, sample) { … }`\n    await vu.get("/a", { name: "A", check: { status: 200 } });\n});\n';
  const checked = applyTranslation(text, job(text, 'scripts/ok-1.groovy'), reply({requestOptions: '{ check: { contains: "ok" } }'}), 'Codex');
  assert.ok(checked.includes('    await vu.get("/a", { name: "A", check: [{ status: 200 }, { contains: "ok" }] });'), checked);
  const hooked = applyTranslation(checked, job(checked, 'scripts/log-2.bsh'), reply({after: 'vu.log.info(`status ${response.status}`);'}), 'Codex');
  assert.ok(hooked.includes('    await vu.get("/a", {\n        name: "A",\n        check: [{ status: 200 }, { contains: "ok" }],\n        after(response, sample) {\n            vu.log.info(`status ${response.status}`);\n        },\n    });'), hooked);
  // A second post-processor on the same request: appended to the hook, under the hook's own names.
  const renamed = hooked.replace('after(response, sample) {', 'after(received, s) {').replace('// Translated from scripts/log-2.bsh', '// TODO(bt import): translate the BeanShell post-processor "Log" (beanshell, 1 line) from scripts/log-2.bsh; again\n    // Translated');
  const appended = applyTranslation(renamed, job(renamed, 'scripts/log-2.bsh'), reply({after: 'if (response.status !== 200) sample.fail("not 200");'}), 'Codex');
  assert.ok(appended.includes('            vu.log.info(`status ${response.status}`);\n            {\n                const response = received;\n                const sample = s;\n                if (response.status !== 200) sample.fail("not 200");\n            }\n        },'), appended);
  assert.equal(typescriptOutline(appended).diagnostics.length, 0);
});

test('nothing is written when the marker block changed, or the code would not parse', () => {
  const sampler = job(IMPORTED, SAMPLER);
  // The user edited the transaction meanwhile: the block is no longer the one sent.
  const edited = IMPORTED.replace('throw new Error("not translated: the JSR223 sampler', 'vu.log.info("by hand"); throw new Error("not translated: the JSR223 sampler');
  assert.throws(() => applyTranslation(edited, sampler, reply({statements: 'vu.vars.total = "6";'}), 'Codex'), /changed or is gone/);
  assert.equal(findMarkers(edited).find((m) => m.script === SAMPLER)!.intact, false);
  assert.throws(() => translationJob(edited, findMarkers(edited).find((m) => m.script === SAMPLER)!), /was changed; translate it by hand/);
  // Translated already (the marker is now the review comment).
  const done = applyTranslation(IMPORTED, sampler, reply({statements: 'vu.vars.total = "6";'}), 'Codex');
  assert.throws(() => applyTranslation(done, sampler, reply({statements: 'vu.vars.total = "6";'}), 'Codex'), /changed or is gone/);
  // The request a pre-processor belongs to was changed.
  const pre = job(IMPORTED, PRE);
  assert.throws(() => applyTranslation(IMPORTED.replace('name: "Login",', 'name: "Log in",'), pre, reply({statements: 'vu.vars.a = "1";'}), 'Codex'), /changed or is gone/);
  // Code that does not parse in place.
  assert.throws(() => applyTranslation(IMPORTED, sampler, reply({statements: '});\nvu.vars.a = "1";'}), 'Codex'), /would not parse/);
  assert.throws(() => applyTranslation(IMPORTED, job(IMPORTED, POST), reply({after: 'vu.vars.a = "1";', requestOptions: '{ name: "Again" }'}), 'Codex'), /already has `name`/);
  assert.throws(() => applyTranslation(IMPORTED, job(IMPORTED, POST), reply({statements: 'vu.vars.a = "1";'}), 'Codex'), /goes on its request/);
});

test('code is put at the marker\'s indentation without its own', () => {
  assert.equal(indentLines('\n    a();\n    if (x) {\n        b();\n    }\n', '  '), '  a();\n  if (x) {\n      b();\n  }');
  assert.equal(indentLines('a();\n\nb();', '    '), '    a();\n\n    b();');
});
