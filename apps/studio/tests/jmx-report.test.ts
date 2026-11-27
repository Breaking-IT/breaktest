import test from 'node:test';
import assert from 'node:assert/strict';
import {groupNotes, noteTarget, noteNames, reportTabs, elementLabel} from '../src/lib/jmx-report.ts';
import type {ImportReport, OutlineNode} from '../src/lib/backend.ts';

const node = (label: string, path: string[], children: OutlineNode[] = []): OutlineNode => ({kind: 'request', label, detail: '', path, line: 1, children});

const outline: OutlineNode[] = [
  node('Browse', ['flows', 'browse'], [
    node('Open shop', ['flows', 'browse', 'steps', '0', 'transaction'], [node('Home', ['flows', 'browse', 'steps', '0', 'transaction', 'steps', '0', 'request'])]),
    node('Home', ['flows', 'browse', 'steps', '1', 'request']),
  ]),
  node('Buy', ['flows', 'buy'], [node('Home', ['flows', 'buy', 'steps', '0', 'request'])]),
];

test('a note points at the deepest name that labels a step, inside its controllers', () => {
  assert.deepEqual(noteNames('Test Plan / Browse / Open shop / Home / Has title'), ['Browse', 'Open shop', 'Home', 'Has title']);
  // The assertion has no step of its own; its request inside "Open shop" is the target.
  assert.equal(noteTarget(outline, 'Shop / Browse / Open shop / Home / Has title')?.path.join('/'), 'flows/browse/steps/0/transaction/steps/0/request');
  assert.equal(noteTarget(outline, 'Shop / Buy / Home')?.path.join('/'), 'flows/buy/steps/0/request');
  assert.equal(noteTarget(outline, 'Shop / Browse')?.path.join('/'), 'flows/browse');
  assert.equal(noteTarget(outline, 'Shop / Elsewhere / Nothing'), null);
});

test('notes with the same reason are grouped, the largest group first', () => {
  const groups = groupNotes([
    {path: 'P / A', element: 'JSR223PreProcessor', reason: 'not translated'},
    {path: 'P / B', element: 'IfController', reason: 'check the condition'},
    {path: 'P / C', element: 'JSR223PreProcessor', reason: 'not translated'},
  ]);
  assert.deepEqual(groups.map((g) => [g.element, g.notes.length]), [['JSR223PreProcessor', 2], ['IfController', 1]]);
});

test('element types read as words', () => {
  assert.equal(elementLabel('HTTPSamplerProxy'), 'HTTP request');
  assert.equal(elementLabel('neoload:variable-extractor'), 'Variable extractor');
  assert.equal(elementLabel('OpenWebSocketSampler'), 'Open web socket sampler');
});

test('the report comes in tabs, the work first, entries grouped', () => {
  const script = (name: string) => ({path: `Shop / ${name}`, element: 'JSR223Sampler', status: 'todo' as const, reason: `translate the JSR223 sampler "${name}" (groovy, 3 lines) from scripts/${name}.groovy; it ran here in JMeter`});
  const report: ImportReport = {
    requests: 5, flows: 1,
    review: [
      {path: 'Plan / Shop / Sign', element: 'JSR223Sampler', reason: 'the script is not translated: the original is in scripts/sign.groovy'},
      {path: 'Rnd', element: 'neoload:variable-random-number', reason: 'changes each iteration'},
      {path: 'Rnd2', element: 'neoload:variable-random-number', reason: 'changes each iteration'},
    ],
    unsupported: [{path: 'Plan / Shop / Socket', element: 'neoload:custom-action', reason: 'not converted'}],
    scripts: [],
    manual: [
      script('Sign'), {...script('Hash'), status: 'translated'},
      {path: 'flows.shop.steps[0].request.url', element: 'request', status: 'todo', reason: 'fix `flows.shop.steps[0].request.url`: `${a_${b}}` is not a variable'},
      {path: 'Shop', element: 'HTTPSamplerProxy', status: 'leftOut', reason: 'HTTPSamplerProxy "/old", disabled'},
      {path: 'Shop', element: 'counter', status: 'approximated', reason: 'shared per worker'},
    ],
  };
  const tabs = Object.fromEntries(reportTabs(report, (reason) => reason.startsWith('translate the')).map((t) => [t.id, t]));
  // The translated script stays listed, done, and is not counted.
  assert.equal(tabs.todo.count, 2);
  assert.deepEqual(tabs.todo.groups.map((g) => g.label), ['Scripts to translate', 'Values to fix']);
  assert.deepEqual([tabs.todo.groups[1].entries[0].title, tabs.todo.groups[1].entries[0].where], ['`${a_${b}}` is not a variable', 'flows.shop.steps[0].request.url']);
  assert.deepEqual(tabs.todo.groups[0].entries.map((e) => [e.title, e.done]), [['"Sign" · groovy, 3 lines', false], ['"Hash" · groovy, 3 lines', true]]);
  // The converter's note on an untranslated script is in To do already.
  assert.deepEqual(tabs.review.groups.map((g) => [g.label, g.entries.length]), [['Variable random number', 2], ['Counter · approximated', 1]]);
  assert.equal(tabs.unsupported.count, 1);
  assert.deepEqual(tabs.leftOut.groups.map((g) => [g.label, g.reason, g.entries[0].title]), [['HTTP request', 'disabled in the original', '"/old"']]);
  assert.equal(tabs.scripts.count, 0);
});
