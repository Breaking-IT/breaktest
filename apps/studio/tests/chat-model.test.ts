import {test} from 'node:test';
import assert from 'node:assert/strict';
import {catalogHint, choiceArguments, effortOptions, modelOptions, OTHER, readChoice, REFRESH, storeChoice, validEffort, validModel, type ModelCatalog} from '../src/lib/chat-model.ts';

function storage(initial: Record<string, string> = {}) {
  const items = new Map(Object.entries(initial));
  return {items, getItem: (key: string) => items.get(key) ?? null, setItem: (key: string, value: string) => { items.set(key, value); }};
}

test('the choice is kept per agent and Default is no entry', () => {
  const s = storage();
  assert.deepEqual(readChoice(s, 'codex'), {});
  storeChoice(s, 'codex', {model: 'gpt-x', effort: 'high'});
  storeChoice(s, 'claude', {model: 'opus'});
  assert.deepEqual(readChoice(s, 'codex'), {model: 'gpt-x', effort: 'high'});
  assert.deepEqual(readChoice(s, 'claude'), {model: 'opus'});
  assert.deepEqual(choiceArguments(readChoice(s, 'claude')), {model: 'opus', effort: null});
  storeChoice(s, 'claude', {});
  assert.deepEqual(JSON.parse(s.items.get('bt-chat-models')!), {codex: {model: 'gpt-x', effort: 'high'}});
  assert.deepEqual(choiceArguments({}), {model: null, effort: null});
});

test('OpenCode max steps persists across turns and clearing it restores the profile default', () => {
  const s = storage();
  storeChoice(s, 'opencode', {model: 'local/qwen', maxSteps: 500});
  assert.deepEqual(readChoice(s, 'opencode'), {model: 'local/qwen', maxSteps: 500});
  storeChoice(s, 'opencode', {model: 'local/qwen'});
  assert.deepEqual(readChoice(s, 'opencode'), {model: 'local/qwen'});
  for (const maxSteps of [0, -2, 1.5, 4294967296, '50']) {
    assert.deepEqual(readChoice(storage({'bt-chat-models': JSON.stringify({opencode: {maxSteps}})}), 'opencode'), {});
  }
  storeChoice(s, 'codex', {maxSteps: 500});
  assert.deepEqual(readChoice(s, 'codex'), {});
});

test('a stored choice of the wrong shape counts as Default', () => {
  for (const saved of ['not json', '[]', JSON.stringify({claude: {model: '--yolo'}}), JSON.stringify({claude: {model: 'a"b', effort: 'high'}})]) {
    assert.deepEqual(readChoice(storage({'bt-chat-models': saved}), 'claude'), {}, saved);
  }
  // Only Codex keeps an effort; Antigravity takes no model.
  const s = storage({'bt-chat-models': JSON.stringify({pi: {model: 'p/m', effort: 'high'}, antigravity: {model: 'x'}, codex: {effort: 'Low"'}})});
  assert.deepEqual(readChoice(s, 'pi'), {model: 'p/m'});
  assert.deepEqual(readChoice(s, 'antigravity'), {});
  assert.deepEqual(readChoice(s, 'codex'), {});
});

test('model names are checked as the backend checks them', () => {
  for (const ok of ['gpt-6.2-astra', 'openrouter/~vendor/model-latest', 'ollama/qwen3:8b', 'claude-opus-4-8[context=1m,effort=high]', 'anthropic/x#high']) assert.ok(validModel(ok), ok);
  for (const bad of ['', '--flag', '-m', 'a b', 'a\nb', 'a"b', "a'b", '$(id)', '`id`', 'a;b', 'x'.repeat(201)]) assert.ok(!validModel(bad), bad);
  assert.ok(validEffort('xhigh'));
  for (const bad of ['', 'High', 'low"', 'a b']) assert.ok(!validEffort(bad), bad);
});

test('the model list starts with Default and ends with Other and Refresh', () => {
  const catalog: ModelCatalog = {models: [{id: 'gpt-b', label: 'GPT-B'}, {id: 'gpt-a'}], default: 'gpt-b', status: 'cache', efforts: ['low', 'medium', 'xhigh']};
  const options = modelOptions('codex', catalog, {});
  assert.deepEqual(options.map(o => o.value), ['', 'gpt-b', 'gpt-a', OTHER, REFRESH]);
  assert.equal(options[0].label, 'Default');
  assert.match(options[0].hint!, /gpt-b/);
  assert.equal(options[1].hint, 'GPT-B');
  assert.deepEqual(options.slice(-2).map(o => o.label), ['Other…', 'Refresh list']);
  // A model entered with Other stays in the list; nothing loaded yet still offers Default and Other.
  assert.deepEqual(modelOptions('pi', null, {model: 'p/custom'}).map(o => o.value), ['', 'p/custom', OTHER, REFRESH]);
  assert.ok(modelOptions('pi', null, {}).at(-1)!.disabled);
  assert.deepEqual(modelOptions('antigravity', catalog, {}).map(o => o.label), ['Default']);
  assert.deepEqual(effortOptions(catalog, {}).map(o => o.label), ['Default (low)', 'low', 'medium', 'xhigh']);
  assert.deepEqual(effortOptions(null, {effort: 'max'}).map(o => o.value), ['', 'low', 'medium', 'high', 'max']);
});

test('a list that could not be loaded says so in one line', () => {
  assert.match(catalogHint('opencode', {models: [], status: 'failed'}), /could not be loaded.*Other/);
  assert.match(catalogHint('copilot', {models: [], status: 'none'}), /no model list/);
  assert.match(catalogHint('antigravity', null), /no model option/);
  assert.equal(catalogHint('claude', {models: [{id: 'opus'}], status: 'configured'}), '');
  assert.equal(catalogHint('pi', {models: [{id: 'a/b'}], status: 'loaded'}), '');
  assert.equal(catalogHint('pi', null), '');
});
