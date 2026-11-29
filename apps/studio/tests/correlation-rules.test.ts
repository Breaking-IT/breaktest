import test from 'node:test';
import assert from 'node:assert/strict';
import { blankRule, deleteRule, filterList, putRule, readRuleFile, ruleFileData, ruleId, ruleList, ruleProblems, setEnabled, variableName, type RuleDef } from '../src/lib/correlation-rules.ts';
import { correlationChoice, groupProposals, groupState, setGroup } from '../src/lib/correlation-review.ts';
import { flowIdFor, httpFlowId, menuDispatcher, projectFlowFile, recentTarget, takenFlowIds } from '../src/lib/app-menu.ts';
import type { CorrelationProposal } from '../src/lib/backend.ts';

const rule = (id: string, extra: Partial<RuleDef> = {}): RuleDef => ({ id, name: id, variableName: id.replace(/-/g, '_'), expression: `${id}=(\\w+)`, ...extra });
const builtin = readRuleFile({ groups: [{ name: 'OAuth', rules: [rule('oauth-a'), rule('oauth-b')] }, { name: 'ASP.NET', rules: [rule('viewstate')] }] });

test('reads every rule file form and writes it back without empty parts', () => {
  assert.deepEqual(readRuleFile(null).groups, []);
  assert.deepEqual(readRuleFile({ rules: [rule('x'), rule('y', { group: 'Shop' })] }).groups.map((g) => [g.name, g.rules.length]), [['Custom', 1], ['Shop', 1]]);
  assert.deepEqual(readRuleFile([rule('x')]).groups[0].rules[0].id, 'x');
  const written = ruleFileData({ groups: [{ name: 'Empty', rules: [] }], disabledRules: [] });
  assert.deepEqual(written, { format: 'breaktest-predefined-correlations-v1', groups: [] });
});

test('lists built-in groups, then own rules; an own rule with a built-in id replaces it', () => {
  const own = readRuleFile({ disabledRules: ['viewstate'], groups: [{ name: 'OAuth', rules: [rule('oauth-b', { name: 'Mine' })] }, { name: 'Shop', rules: [rule('cart', { enabled: false })] }] });
  const list = ruleList(builtin, own);
  assert.deepEqual(list.map((g) => [g.name, g.rows.map((r) => `${r.rule.id}:${r.builtin ? 'b' : 'u'}:${r.enabled ? 'on' : 'off'}`)]), [
    ['OAuth', ['oauth-a:b:on', 'oauth-b:u:on']],
    ['ASP.NET', ['viewstate:b:off']],
    ['Shop', ['cart:u:off']],
  ]);
  assert.equal(list[0].rows[1].overridden, true);
  assert.deepEqual(filterList(list, 'CART').map((g) => g.name), ['Shop']);
  assert.deepEqual(filterList(list, 'oauth').flatMap((g) => g.rows).length, 2, 'a group name match keeps the group');
});

test('switches built-in rules through disabledRules and own rules with enabled, a group at a time', () => {
  let own = readRuleFile({ groups: [{ name: 'Shop', rules: [rule('cart'), rule('basket')] }] });
  const all = ruleList(builtin, own).flatMap((g) => g.rows);
  own = setEnabled(own, all, false);
  assert.deepEqual(own.disabledRules, ['oauth-a', 'oauth-b', 'viewstate']);
  assert.deepEqual(own.groups[0].rules.map((r) => r.enabled), [false, false]);
  assert.ok(ruleList(builtin, own).every((g) => g.rows.every((r) => !r.enabled)));
  const oauth = ruleList(builtin, own).find((g) => g.name === 'OAuth')!;
  own = setEnabled(own, oauth.rows, true);
  assert.deepEqual(own.disabledRules, ['viewstate']);
  own = setEnabled(own, ruleList(builtin, own).find((g) => g.name === 'Shop')!.rows, true);
  assert.ok(own.groups[0].rules.every((r) => !('enabled' in r)));
});

test('adds, edits, moves and deletes own rules', () => {
  let own = readRuleFile(null);
  own = putRule(own, 'Shop', { ...rule('cart'), group: 'ignored' });
  assert.deepEqual(own.groups, [{ name: 'Shop', rules: [rule('cart')] }]);
  own = putRule(own, 'Shop', rule('cart-id', { name: 'Cart' }), 'cart');
  assert.deepEqual(own.groups[0].rules.map((r) => r.id), ['cart-id']);
  own = putRule(own, 'Checkout', rule('cart-id'), 'cart-id');
  assert.deepEqual(own.groups.map((g) => g.name), ['Checkout'], 'the emptied group goes');
  own = { ...own, disabledRules: ['cart-id'] };
  own = deleteRule(own, 'cart-id');
  assert.deepEqual(own, { format: 'breaktest-predefined-correlations-v1', disabledRules: [], groups: [] });
});

test('names, ids and problems of a rule', () => {
  const taken = new Set(['new-rule', 'oauth-a']);
  assert.equal(ruleId('New rule', taken), 'new-rule-2');
  assert.equal(blankRule(taken).id, 'new-rule-2');
  assert.equal(variableName('Cart ID (shop)'), 'cart_id_shop');
  assert.equal(variableName('2fa code'), 'v_2fa_code');
  assert.deepEqual(ruleProblems(rule('cart'), 'Shop', taken), []);
  assert.equal(ruleProblems(rule('oauth-a'), 'Shop', taken).length, 1);
  assert.equal(ruleProblems({ ...rule('x'), variableName: '1x' }, 'Shop', taken).length, 1);
  assert.equal(ruleProblems({ ...rule('x'), extractorType: 'JSON_PATH', expression: 'token' }, 'Shop', taken).length, 1);
  assert.equal(ruleProblems({ ...rule('x'), expression: ' ', maxMatches: 0 }, '', taken).length, 3);
});

const proposal = (id: string, group: string, generic: boolean): CorrelationProposal => ({
  id, rule: generic ? 'generic' : id, group, name: id, variable: id, value: 'value-123456', source: 0, sourceLabel: 'GET /', targets: [1], targetLabels: ['POST /'], generic, enabled: !generic, extract: {},
});

test('the wizard switches a whole group of proposals on or off', () => {
  const groups = groupProposals([proposal('a', 'ASP.NET', false), proposal('a2', 'ASP.NET', false), proposal('g1', 'Generic', true), proposal('g2', 'Generic', true)]);
  const generic = groups.find((g) => g.generic)!;
  assert.equal(groupState({}, generic), 'none');
  let chosen = setGroup({}, generic, true);
  assert.equal(groupState(chosen, generic), 'all');
  chosen = setGroup(chosen, groups[0], false);
  assert.equal(groupState({ ...chosen, a: true }, groups[0]), 'some');
  const all = groups.flatMap((g) => g.items);
  assert.deepEqual(correlationChoice(all, chosen, []), { noRules: false, generic: false, skip: ['a', 'a2'], include: ['g1', 'g2'], ruleFiles: [] });
});

test('the menu runs an action once when the menu and the shortcut both deliver it', () => {
  let clock = 0;
  const ran: string[] = [];
  const dispatch = menuDispatcher({ save: () => ran.push('save'), run: () => ran.push('run') }, () => clock);
  assert.equal(dispatch('save'), true);
  clock = 100;
  assert.equal(dispatch('save'), true, 'the same source repeating is deliberate');
  assert.equal(dispatch('save', 'menu'), false, 'the other source within the window is the same key press');
  assert.equal(dispatch('run', 'menu'), true);
  assert.equal(dispatch('run', 'menu'), true);
  assert.equal(dispatch('run', 'keyboard'), false);
  clock = 1000;
  assert.equal(dispatch('run'), true, 'a later press runs again');
  assert.equal(dispatch('unknown'), false);
  assert.deepEqual(ran, ['save', 'save', 'run', 'run', 'run']);
  const recent = [{ path: '/a/breaktest.config.ts', name: 'A' }, { path: '/b.ts', name: 'B' }];
  assert.equal(recentTarget('recent:1', recent), '/b.ts');
  assert.equal(recentTarget('recent:7', recent), null);
  assert.equal(recentTarget('save', recent), null);
  assert.equal(flowIdFor('Shop Checkout.har'), 'shop-checkout');
  assert.equal(flowIdFor('shop.har', ['shop']), 'shop-2');
  assert.equal(flowIdFor('.har'), 'recorded');
  // The HTTP flow saved from a validation is named after the flow's file, else its name.
  assert.equal(httpFlowId('flows/browse-shop.ts#default', 'Browse shop'), 'browse-shop-http');
  assert.equal(httpFlowId('flows/browse-shop.ts#default', 'Browse shop', ['browse-shop-http']), 'browse-shop-http-2');
  assert.equal(httpFlowId('shop', 'Shop'), 'shop-http');
  assert.equal(httpFlowId(null, 'Check out'), 'check-out-http');
  assert.equal(httpFlowId(null, null), 'flow-http');
  // The open project's flows: by module file and export.
  const taken = takenFlowIds(['flows/checkout.ts#checkout', 'breaktest.config.ts#main', 'flows/shop.ts#shop', 'flows/a-b.ts#aB']);
  assert.deepEqual(taken, ['checkout', 'checkout', 'breaktest.config', 'main', 'shop', 'shop', 'a-b', 'aB']);
  assert.equal(flowIdFor('shop.har', taken), 'shop-2');
  assert.equal(flowIdFor('A b.har', taken), 'a-b-2');
  assert.equal(projectFlowFile('shop'), 'flows/shop.ts');
  assert.equal(projectFlowFile(''), 'flows/….ts');
});
