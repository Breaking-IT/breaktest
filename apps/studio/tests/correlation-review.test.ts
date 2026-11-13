import test from 'node:test';
import assert from 'node:assert/strict';
import { correlationChoice, groupProposals } from '../src/lib/correlation-review.ts';
import type { CorrelationProposal } from '../src/lib/backend.ts';

const proposal = (id: string, group: string, generic: boolean): CorrelationProposal => ({
  id, rule: generic ? 'generic' : id, group, name: id, variable: id, value: 'value-123456', source: 0, sourceLabel: 'GET /', targets: [1], targetLabels: ['POST /'], generic, enabled: !generic, extract: {},
});

test('groups rule families first and generic candidates last', () => {
  const groups = groupProposals([proposal('g1', 'Generic', true), proposal('a', 'ASP.NET', false), proposal('o', 'OAuth', false), proposal('a2', 'ASP.NET', false)]);
  assert.deepEqual(groups.map((g) => [g.title, g.items.length]), [['ASP.NET', 2], ['OAuth', 1], ['Generic candidates', 1]]);
});

test('sends only what was switched against the defaults', () => {
  const all = [proposal('a', 'ASP.NET', false), proposal('o', 'OAuth', false), proposal('g1', 'Generic', true), proposal('g2', 'Generic', true)];
  const choice = correlationChoice(all, { a: false, o: true, g1: true }, ['rules.json']);
  assert.deepEqual(choice, { noRules: false, generic: false, skip: ['a'], include: ['g1'], ruleFiles: ['rules.json'] });
  assert.deepEqual(correlationChoice(all, {}, []).skip, []);
});
