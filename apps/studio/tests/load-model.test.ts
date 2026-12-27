import test from 'node:test';
import assert from 'node:assert/strict';
import { setValue, addEntry, addStage, entryProfileOptions, limitOf, showsEntryProfile, loadSeries, plannedPeaks, modelSwitchLoses, modelSwitchQuestion, pacingOf, parseDuration, parseRate, removeStage, setLimit, setModel, setPacing, setStageField, stack, stagesOf, testProfileOf, valueAt } from '../src/lib/load-model.ts';

// A test's form model (typescript-forms.ts), as the test screen edits it.
const plan: any = { version: 3, name: 'Shop', tests: { load: { duration: '10m', flows: [{ flow: 'browse' }] } } };
const original = structuredClone(plan);
const entry = ['tests', 'load', 'flows', 0];
const at = (data: any) => data.tests.load.flows[0];

test('durations and rates read as the engine reads them', () => {
  assert.equal(parseDuration('1m30s'), 90);
  assert.equal(parseDuration('500ms'), 0.5);
  assert.equal(parseDuration('2h'), 7200);
  assert.equal(parseDuration('0'), 0);
  assert.equal(parseDuration('10'), null);
  assert.equal(parseRate('6/min'), 0.1);
  assert.equal(parseRate(2), 2);
  assert.equal(parseRate('2/s'), 2);
  assert.equal(parseRate('fast'), null);
});

test('a closed entry without stages shows its one default user, and the first edit writes it', () => {
  assert.deepEqual(stagesOf(at(plan)), { stages: [{}], written: false });
  const users = setStageField(plan, entry, 0, 'users', '25');
  assert.deepEqual(at(users).stages, [{ users: 25 }]);
  // An edit is a new model: the one it was made from stays as it was.
  assert.deepEqual(plan, original);
  const added = addStage(plan, entry);
  assert.deepEqual(at(added).stages, [{ users: 1 }, { users: 10, ramp: '1m' }]);
  const hold = setStageField(added, entry, 0, 'hold', '2m');
  assert.deepEqual(at(hold).stages[0], { users: 1, hold: '2m' });
  assert.throws(() => setStageField(plan, entry, 0, 'users', 'many'), /whole number/);
  assert.throws(() => setStageField(plan, entry, 0, 'ramp', 'soon'), /time/);
});

test('removing or clearing the last closed stage goes back to the default', () => {
  const one = setStageField(plan, entry, 0, 'users', '5');
  assert.equal('stages' in at(removeStage(one, entry, 0)), false);
  assert.equal('stages' in at(setStageField(one, entry, 0, 'users', '')), false);
  const two = addStage(one, entry);
  assert.deepEqual(at(removeStage(two, entry, 0)).stages, [{ users: 10, ramp: '1m' }]);
});

test('switching the model keeps only what that model reads; closed is not written', () => {
  let text = setLimit(setPacing(addStage(plan, entry), entry, 'fixed', '15s'), entry, 'loops');
  assert.equal(at(text).loops, 1);
  assert.equal(at(text).pacing, '15s');
  text = setModel(text, entry, 'open');
  assert.deepEqual(at(text), { flow: 'browse', model: 'open', stages: [{ rate: 1 }] });
  assert.deepEqual(Object.keys(at(text)), ['flow', 'model', 'stages']);
  text = addStage(text, entry);
  assert.deepEqual(at(text).stages[1], { rampTo: 2, ramp: '1m' });
  assert.throws(() => removeStage(setModel(plan, entry, 'open'), entry, 0), /needs a stage/);
  text = setStageField(text, entry, 0, 'rate', '6/min');
  assert.equal(at(text).stages[0].rate, '6/min');
  text = setModel(text, entry, 'closed');
  assert.deepEqual(at(text), { flow: 'browse' });
  assert.equal(setModel(plan, entry, 'closed'), plan);
});

test('per-user limits: no limit by default, loops starting at one, a duration, or both', () => {
  assert.equal(limitOf(at(plan)), 'none');
  const loops = setLimit(plan, entry, 'loops');
  assert.equal(at(loops).loops, 1);
  const duration = setLimit(loops, entry, 'duration');
  assert.equal('loops' in at(duration), false);
  assert.equal(at(duration).duration, '5m');
  assert.equal(limitOf(at(setLimit(duration, entry, 'both'))), 'both');
  assert.deepEqual(at(setLimit(duration, entry, 'none')), { flow: 'browse' });
});

test('pacing is written in its shortest form', () => {
  const fixed = setPacing(plan, entry, 'fixed', '15s');
  assert.equal(at(fixed).pacing, '15s');
  assert.deepEqual(pacingOf(at(fixed)), { mode: 'fixed', min: '15s', max: '' });
  const random = setPacing(fixed, entry, 'random');
  assert.deepEqual(at(random).pacing, { min: '15s', max: '30s' });
  assert.equal(pacingOf(at(random)).mode, 'random');
  const gaussian = setPacing(random, entry, 'gaussian', undefined, '40s');
  assert.deepEqual(at(gaussian).pacing, { min: '15s', max: '40s', distribution: 'gaussian' });
  assert.equal(pacingOf({ pacing: { min: '5s', distribution: 'fixed' } }).mode, 'fixed');
  assert.equal('pacing' in at(setPacing(gaussian, entry, 'none')), false);
  assert.throws(() => setPacing(plan, entry, 'fixed', 'later'), /time/);
});

test('a flow entry is added to a test, and the list is created when missing', () => {
  const added = addEntry(plan, ['tests', 'load'], 'checkout');
  assert.equal(added.index, 1);
  assert.deepEqual((added.data as any).tests.load.flows[1], { flow: 'checkout' });
  const fresh = addEntry({ tests: { t: { duration: '1m' } } }, ['tests', 't'], 'a');
  assert.deepEqual((fresh.data as any).tests.t.flows, [{ flow: 'a' }]);
  // Results tell entries apart by name: a second entry of a flow gets its own.
  const twice = addEntry(addEntry(plan, ['tests', 'load'], 'browse', 'Browse').data, ['tests', 'load'], 'browse', 'Browse');
  assert.deepEqual((twice.data as any).tests.load.flows.slice(1), [{ flow: 'browse', name: 'Browse 2' }, { flow: 'browse', name: 'Browse 3' }]);
  const empty = addEntry({ tests: { t: { duration: '1m', flows: [] } } }, ['tests', 't'], 'a');
  assert.deepEqual(empty, { data: { tests: { t: { duration: '1m', flows: [{ flow: 'a' }] } } }, index: 0 });
});

test('keys the test screen adds go to their place in the entry and the test', () => {
  let text: any = { tests: { load: { duration: '10m', flows: [{ flow: 'browse', stages: [{ users: 2 }], arrivals: 'random' }] } } };
  text = setPacing(setLimit(text, entry, 'loops'), entry, 'fixed', '5s');
  assert.deepEqual(Object.keys(at(text)), ['flow', 'stages', 'loops', 'pacing', 'arrivals']);
  text = setValue(text, ['tests', 'load', 'profile'], 'acc');
  assert.deepEqual(Object.keys(text.tests.load), ['duration', 'profile', 'flows']);
  assert.deepEqual(Object.keys(at(setValue(text, [...entry, 'name'], 'Shoppers'))).slice(0, 2), ['flow', 'name']);
});

test('the chart follows stages, holds the last one to the test duration and cuts there', () => {
  const { duration, series } = loadSeries({
    duration: '10m',
    flows: [
      { flow: 'browse', name: 'Browsers', stages: [{ users: 10, ramp: '30s', hold: '2m' }, { users: 20, ramp: '1m' }] },
      { flow: 'checkout', model: 'open', stages: [{ rate: '6/min', ramp: '10m' }] },
      { flow: 'smoke' },
      { flow: 'late', stages: [{ users: 0, hold: '9m' }, { users: 4, ramp: '2m' }] },
    ],
  }, (id) => id === 'checkout' ? 'Purchase' : id);
  assert.equal(duration, 600);
  assert.deepEqual(series[0].points, [[0, 0], [30, 10], [150, 10], [210, 20], [600, 20]]);
  assert.equal(series[0].name, 'Browsers');
  assert.equal(series[1].name, 'Purchase');
  assert.equal(series[1].model, 'open');
  assert.deepEqual(series[1].points, [[0, 0], [0, 0.1], [600, 0.1]]);
  assert.deepEqual(series[2].points, [[0, 0], [0, 1], [600, 1]]);
  assert.deepEqual(series[3].points, [[0, 0], [540, 0], [600, 2]]);
});

test('stages that end at zero end the entry; in a sequence the next one starts there', () => {
  const { series } = loadSeries({ duration: '5m', order: 'sequence', flows: [
    { flow: 'a', stages: [{ users: 2, ramp: '1m' }, { users: 0, ramp: '1m' }] },
    { flow: 'b', stages: [{ users: 3 }] },
  ] });
  assert.deepEqual(series[0].points, [[0, 0], [60, 2], [120, 0]]);
  assert.equal(series[0].endless, false);
  assert.deepEqual(series[1].points, [[120, 0], [120, 3], [300, 3]]);
});

test('stacked bands add up, steps included', () => {
  const { series } = loadSeries({ duration: '2m', flows: [{ flow: 'a', stages: [{ users: 2, ramp: '1m' }] }, { flow: 'b', stages: [{ users: 3 }] }] });
  assert.equal(valueAt(series[1].points, 0, 'left'), 0);
  assert.equal(valueAt(series[1].points, 0, 'right'), 3);
  assert.equal(valueAt(series[0].points, 30, 'left'), 1);
  const [a, b] = stack(series);
  assert.deepEqual(a.top, [[0, 0], [60, 2], [120, 2]]);
  assert.deepEqual(b.top, [[0, 0], [0, 3], [60, 5], [120, 5]]);
  assert.deepEqual(b.bottom, a.top);
});

test('rates are read as the engine reads them', () => {
  for (const [text, perSecond] of [['6/min', 0.1], ['6/m', 0.1], ['2/s', 2], ['2/sec', 2], ['36/h', 0.01], [' 3 / min ', 0.05], ['1.5', 1.5], ['0', 0], ['0/whatever', 0], [4, 4]] as const) assert.equal(parseRate(text), perSecond, String(text));
  // Units the engine does not know, a count of 0 or less with a unit, and no number at all.
  for (const text of ['6/minute', '6/2m', '6/second', '1/hour', '6/ms', '-1/s', '-2', 'fast', '6/', '/s', 'inf/s', -1]) assert.equal(parseRate(text), null, String(text));
  // What the engine rejects is not written.
  const open = { tests: { load: { duration: '10m', flows: [{ flow: 'browse', model: 'open', stages: [{ rate: 1 }] }] } } };
  assert.throws(() => setStageField(open, entry, 0, 'rate', '6/minute'), /s, sec, m, min or h/);
  assert.equal(at(setStageField(open, entry, 0, 'rate', '6/min')).stages[0].rate, '6/min');
});

test('switching the model asks first only when set values would go', () => {
  assert.deepEqual(modelSwitchLoses({ flow: 'a' }, 'open'), []);
  assert.deepEqual(modelSwitchLoses({ flow: 'a', stages: [{ users: 1 }] }, 'open'), []);
  assert.deepEqual(modelSwitchLoses({ flow: 'a', loops: 3, pacing: '5s', stages: [{ users: 10, ramp: '1m' }] }, 'open'), ['loops', 'pacing', 'stages']);
  assert.deepEqual(modelSwitchLoses({ flow: 'a', duration: '5m' }, 'open'), ['duration']);
  assert.deepEqual(modelSwitchLoses({ flow: 'a', model: 'open', stages: [{ rate: 1 }] }, 'closed'), []);
  assert.deepEqual(modelSwitchLoses({ flow: 'a', model: 'open', arrivals: 'even', stages: [{ rate: 1 }] }, 'closed'), []);
  assert.deepEqual(modelSwitchLoses({ flow: 'a', model: 'open', arrivals: 'random', maxUsers: 5, stages: [{ rate: 2 }] }, 'closed'), ['arrivals', 'stages']);
  // Already that model: nothing goes.
  assert.deepEqual(modelSwitchLoses({ flow: 'a', loops: 3 }, 'closed'), []);
});

test('the question before a model switch names what goes', () => {
  assert.deepEqual(modelSwitchQuestion('open', ['stages']), { title: 'Switch to the open model?', message: 'This removes the stages of this flow entry.', confirm: 'Switch to open' });
  assert.equal(modelSwitchQuestion('open', ['loops', 'duration', 'stages']).message, 'This removes the loops, user duration and stages of this flow entry.');
  assert.equal(modelSwitchQuestion('closed', ['arrivals', 'stages']).title, 'Switch to the closed model?');
});

test("a flow entry runs with the test's profile unless it picks its own", () => {
  // The test's profile, else the project's default.
  assert.equal(testProfileOf({ profile: 'prod' }, 'acc'), 'prod');
  assert.equal(testProfileOf({}, 'acc'), 'acc');
  assert.equal(testProfileOf({}, null), null);
  const profiles = ['acc', 'prod'];
  // The first choice is the fallback, written as no `profile`, and names the profile it means.
  assert.deepEqual(entryProfileOptions({ flow: 'a' }, 'acc', profiles), [
    { value: '', label: 'Test profile (acc)' }, { value: 'acc', label: 'acc' }, { value: 'prod', label: 'prod' },
  ]);
  assert.equal(entryProfileOptions({ flow: 'a' }, null, profiles)[0].label, 'Test profile');
  assert.deepEqual(entryProfileOptions({ flow: 'a', profile: 'gone' }, 'acc', profiles).at(-1), { value: 'gone', label: 'gone (missing)' });
  // Picking one writes it after the name; the test's profile again takes it out.
  const picked = setValue({ tests: { load: { duration: '1m', flows: [{ flow: 'a', name: 'A', stages: [{ users: 2 }] }] } } }, [...entry, 'profile'], 'prod');
  assert.deepEqual(Object.keys(at(picked)), ['flow', 'name', 'profile', 'stages']);
  assert.equal('profile' in at(setValue(picked, [...entry, 'profile'], '')), false);
  // Offered from two entries on, whatever the number of profiles; one entry only when it sets one.
  assert.equal(showsEntryProfile([{ flow: 'a' }], { flow: 'a' }), false);
  assert.equal(showsEntryProfile([{ flow: 'a', profile: 'prod' }], { flow: 'a', profile: 'prod' }), true);
  assert.equal(showsEntryProfile([{ flow: 'a' }, { flow: 'a', name: 'A 2' }], { flow: 'a' }), true);
  // Switching the model keeps the entry's profile.
  assert.equal(at(setModel(picked, entry, 'open')).profile, 'prod');
});

test('a user with a duration of its own leaves that long after its start, or when its stage takes it away', () => {
  const one = (entry: any, duration = '10m') => loadSeries({ duration, flows: [entry] }).series[0];
  // Users start over the ramp and each leaves two minutes after its own start.
  const own = one({ flow: 'a', duration: '2m', stages: [{ users: 10, ramp: '1m' }] });
  assert.deepEqual(own.points, [[0, 0], [60, 10], [120, 10], [180, 0]]);
  assert.equal(own.endless, false);
  // The ramp down takes the latest-started first; a user's own duration ends the earliest ones.
  assert.deepEqual(one({ flow: 'a', duration: '2m', stages: [{ users: 10, ramp: '1m', hold: '30s' }, { users: 0, ramp: '1m' }] }).points, [[0, 0], [60, 10], [90, 10], [120, 5], [135, 0]]);
  // A stage without `users` goes to 0, as in the engine.
  assert.deepEqual(one({ flow: 'a', stages: [{ users: 4, ramp: '1m' }, { ramp: '1m' }] }).points, [[0, 0], [60, 4], [120, 0]]);
  // In a sequence the next entry starts when the last user has left.
  const { series } = loadSeries({ duration: '10m', order: 'sequence', flows: [{ flow: 'a', duration: '1m', stages: [{ users: 4, ramp: '1m' }] }, { flow: 'b', stages: [{ users: 2 }] }] });
  assert.deepEqual(series[1].points, [[120, 0], [120, 2], [600, 2]]);
});

test('an entry with loops ends when its users finish: drawn to the end of its stages, the rest dashed', () => {
  const { series } = loadSeries({ duration: '10m', order: 'sequence', flows: [
    { flow: 'a', loops: 3, stages: [{ users: 10, ramp: '1m' }] },
    { flow: 'b', stages: [{ users: 2 }] },
    { flow: 'c', stages: [{ users: 1 }] },
  ] });
  assert.deepEqual(series[0].points, [[0, 0], [60, 10]]);
  assert.deepEqual(series[0].tail, [[60, 10], [600, 10]]);
  assert.equal(series[0].note, 'ends when its users finish');
  assert.equal(series[0].uncertain, false);
  // The entries after it start when it has finished: not at a fixed time.
  for (const s of series.slice(1)) { assert.equal(s.uncertain, true); assert.equal(s.note, "starts when a's users finish"); }
  // Together, the others are not affected.
  const together = loadSeries({ duration: '10m', flows: [{ flow: 'a', loops: 1 }, { flow: 'b' }] }).series;
  assert.equal(together[0].note, 'ends when its users finish');
  assert.equal(together[1].uncertain, false);
  assert.equal(together[1].note, null);
});

test('an open entry ending on a rate of 0 ends where its last ramp ends, whatever its hold', () => {
  const { series } = loadSeries({ duration: '10m', order: 'sequence', flows: [
    { flow: 'a', model: 'open', stages: [{ rate: 2, ramp: '1m', hold: '1m' }, { rampTo: 0, ramp: '1m', hold: '5m' }] },
    { flow: 'b', stages: [{ users: 2 }] },
  ] });
  assert.deepEqual(series[0].points, [[0, 0], [0, 2], [60, 2], [120, 2], [180, 0]]);
  assert.equal(series[0].endless, false);
  assert.deepEqual(series[1].points, [[180, 0], [180, 2], [600, 2]]);
  // A last stage that ends at once on 0.
  assert.deepEqual(loadSeries({ duration: '10m', flows: [{ flow: 'a', model: 'open', stages: [{ rate: 1, ramp: '1m' }, { rate: 0, hold: '2m' }] }] }).series[0].points, [[0, 0], [0, 1], [60, 1], [60, 0]]);
});

test('planned peak combines concurrent entries in each unit and clips at the test duration', () => {
  const flows = [
    {flow:"browse", stages:[{users:100, ramp:"20s"}]},
    {flow:"login", stages:[{users:10}]},
    {flow:"checkout", model:"open", stages:[{rate:"60/min", rampTo:11, ramp:"10s"}]},
  ];
  assert.deepEqual(plannedPeaks({duration:"10s", flows}), [{model:"closed",peak:60},{model:"open",peak:11}]);
  assert.deepEqual(plannedPeaks({flows:[{stages:[{users:"${peak}"}]}]}), []);
});

test('shared iteration caps survive model changes and make sequence timing uncertain', () => {
  const capped = setValue(plan, [...entry, 'maxIterations'], 101);
  assert.equal(at(setModel(capped, entry, 'open')).maxIterations, 101);
  const { series } = loadSeries({duration:'1m', order:'sequence', flows:[at(capped), {flow:'next'}]});
  assert.match(series[0].note ?? '', /101 iterations total/);
  assert.equal(series[1].uncertain, true);
});

test('shared iteration caps leave a finite start and a dashed tail in sequences', () => {
  for (const model of ['open', 'closed']) {
    const open = model === 'open';
    const load = {duration:'10m', order:'sequence', flows:[
      {flow:'first', model, stages:[open ? {rate:0, rampTo:10, ramp:'1m'} : {users:10, ramp:'1m'}], maxIterations:101},
      {flow:'second', model, stages:[open ? {rate:5} : {users:5}]},
    ]};
    const [first, second] = loadSeries(load).series;
    assert.deepEqual(first.tail, [[60,10],[600,10]]);
    assert.equal(second.uncertain,true);
    assert.deepEqual(second.points.at(-1),[600,5]);
    assert.deepEqual(plannedPeaks(load),[{model,peak:15}]);
  }
});

test('concurrent peaks include possible tails without stacking them in the chart', () => {
  for (const limit of [{maxIterations:100000}, {loops:10000}]) {
    const plan = {duration:'10m',flows:[
      {flow:'first',stages:[{users:10}],...limit},
      {flow:'second',stages:[{users:50,ramp:'5m'}]}
    ]};
    assert.deepEqual(plannedPeaks(plan),[{model:'closed',peak:60}]);
    const {series} = loadSeries(plan);
    assert.deepEqual(series[0].tail,[[0,10],[600,10]]);
    assert.equal(stack(series).at(-1)!.top.at(-1)![1],50);
  }
  assert.deepEqual(plannedPeaks({duration:'10m',flows:[
    {flow:'first',model:'open',stages:[{rate:10}],maxIterations:100000},
    {flow:'second',model:'open',stages:[{rate:0,rampTo:50,ramp:'5m'}]}
  ]}),[{model:'open',peak:60}]);
});
