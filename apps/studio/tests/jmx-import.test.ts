import test from 'node:test';
import assert from 'node:assert/strict';
import {errorText, importJmxFile, type JmxImportState} from '../src/lib/jmx-import.ts';
import type {JmxImported} from '../src/lib/backend.ts';

const imported: JmxImported = {path: '/plans/shop-plan/breaktest.config.ts', summary: '3 requests', report: {requests: 3, flows: 1, review: [], unsupported: [], scripts: [], manual: []}};

test('a JMX that does not convert shows the error instead of nothing', async () => {
  const shown: JmxImportState[] = [];
  let opened = false;
  // A Tauri command rejects with the error text itself.
  const result = await importJmxFile('/plans/shop.jmx', {
    convert: async () => { throw 'Step `sample` needs manual TypeScript conversion; nothing was written'; },
    open: async () => { opened = true; },
    show: (state) => shown.push(state),
  });
  assert.equal(result, null);
  assert.equal(opened, false);
  assert.deepEqual(shown, [
    {phase: 'converting', source: '/plans/shop.jmx'},
    {phase: 'failed', source: '/plans/shop.jmx', error: 'Step `sample` needs manual TypeScript conversion; nothing was written'},
  ]);
});

test('a converted project that does not open says so, and where it was written', async () => {
  const shown: JmxImportState[] = [];
  const result = await importJmxFile('/plans/shop.jmx', {
    convert: async () => imported,
    open: async () => { throw new Error('breaktest.config.ts: syntax error'); },
    show: (state) => shown.push(state),
  });
  assert.equal(result, null);
  assert.deepEqual(shown.at(-1), {phase: 'failed', source: '/plans/shop.jmx', error: 'Converted to /plans/shop-plan/breaktest.config.ts, but the project did not open: breaktest.config.ts: syntax error'});
});

test('a JMX that converts and opens ends with nothing left to show', async () => {
  const shown: JmxImportState[] = [];
  const opened: string[] = [];
  const result = await importJmxFile('/plans/shop.jmx', {convert: async () => imported, open: async (path) => { opened.push(path); }, show: (state) => shown.push(state)});
  assert.equal(result, imported);
  assert.deepEqual(opened, [imported.path]);
  assert.deepEqual(shown, [{phase: 'converting', source: '/plans/shop.jmx'}, null]);
});

test('every rejection becomes text a person can read', () => {
  assert.equal(errorText('plain'), 'plain');
  assert.equal(errorText(new Error('boom')), 'boom');
  assert.equal(errorText({message: 'from a bridge'}), 'from a bridge');
  assert.equal(errorText({code: 2}), '{"code":2}');
  assert.equal(errorText(undefined), 'undefined');
});

test('a failure without text does not name JMX, since a NeoLoad project goes the same way', async () => {
  const shown: JmxImportState[] = [];
  await importJmxFile('/plans/shop-neoload.zip', {
    convert: async () => { throw ' '; },
    open: async () => {},
    show: (state) => shown.push(state),
  });
  assert.deepEqual(shown[1], {phase: 'failed', source: '/plans/shop-neoload.zip', error: 'The file could not be converted.'});
});
