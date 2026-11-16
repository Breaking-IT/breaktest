import test from 'node:test';
import assert from 'node:assert/strict';
import { DEFAULT_THINK_NAMES, isVariableName, thinkChoice, thinkOffered, thinkProblem } from '../src/lib/think-time.ts';

test('the option is offered for fixed, random and gaussian only', () => {
  assert.deepEqual((['asRecorded', 'fixed', 'random', 'gaussian', 'none'] as const).map(thinkOffered), [false, true, true, true, false]);
});

test('the importer gets names only when the option is on and the mode has a pause', () => {
  assert.deepEqual(thinkChoice('random', true, DEFAULT_THINK_NAMES), { min: 'thinkMin', max: 'thinkMax', fixed: 'thinkTime' });
  assert.deepEqual(thinkChoice('fixed', true, { ...DEFAULT_THINK_NAMES, fixed: ' wait ' }), { min: 'thinkMin', max: 'thinkMax', fixed: 'wait' });
  assert.equal(thinkChoice('random', false, DEFAULT_THINK_NAMES), null);
  assert.equal(thinkChoice('asRecorded', true, DEFAULT_THINK_NAMES), null);
  assert.equal(thinkChoice('none', true, DEFAULT_THINK_NAMES), null);
});

test('variable names follow the template language', () => {
  for (const good of ['thinkMin', '_x', 'a1', 'pause.short', 'token-1']) assert.ok(isVariableName(good), good);
  for (const bad of ['', '1a', 'has space', 'a}b', '${x}', '-a', '.a', 'é']) assert.ok(!isVariableName(bad), bad);
});

test('names are checked only for the mode that uses them', () => {
  assert.equal(thinkProblem('random', true, DEFAULT_THINK_NAMES), '');
  assert.match(thinkProblem('random', true, { ...DEFAULT_THINK_NAMES, min: '1 bad' }), /"1 bad" cannot be the minimum think time variable/);
  assert.match(thinkProblem('random', true, { ...DEFAULT_THINK_NAMES, max: '' }), /maximum think time/);
  assert.match(thinkProblem('random', true, { ...DEFAULT_THINK_NAMES, max: 'thinkMin' }), /different variable names/);
  assert.equal(thinkProblem('random', false, { ...DEFAULT_THINK_NAMES, min: '1 bad' }), '', 'off is never a problem');
  assert.equal(thinkProblem('fixed', true, { ...DEFAULT_THINK_NAMES, min: '1 bad' }), '');
  assert.match(thinkProblem('fixed', true, { ...DEFAULT_THINK_NAMES, fixed: 'a b' }), /think time variable/);
  assert.equal(thinkProblem('none', true, { ...DEFAULT_THINK_NAMES, min: '1 bad' }), '');
});
