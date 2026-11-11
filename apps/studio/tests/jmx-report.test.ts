import test from 'node:test';
import assert from 'node:assert/strict';
import {groupNotes, noteTarget, noteNames} from '../src/lib/jmx-report.ts';
import type {OutlineNode} from '../src/lib/backend.ts';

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
