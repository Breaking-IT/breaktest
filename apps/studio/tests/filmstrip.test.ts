// The filmstrip of a validation (`--filmstrip`): the frames kept within the window's budget,
// those of a transaction on its time axis, the frame at a time, the strip's cells, and the
// option that asks for it.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { applyAction, emptyValidation, isCommand, lightAction, lightState, readOptions, runOptions, storeOptions } from '../src/lib/validation-state.ts';
import { addFilmFrame, emptyFilm, filmByFlow, frameAt, groupFilm, MAX_FILM_CHARS, MAX_FILM_FRAMES, nextStart, offsetText, stripCells, type FilmFrame } from '../src/lib/filmstrip.ts';
import { validationEvents } from '../src/lib/mock-validation.ts';
import type { EngineEvent } from '../src/lib/backend.ts';

const shot = (startMs: number, image = `img${startMs}`, extra: Record<string, unknown> = {}): EngineEvent =>
  ({ type: 'filmstripFrame', page: 'p1', image, width: 480, height: 270, startMs, flowId: 'f', flowName: 'F', transactionId: 't', ...extra });
const run = (events: EngineEvent[]) => {
  const state = emptyValidation();
  applyAction(state, { type: 'reset', phase: '', agent: false });
  applyAction(state, { type: 'events', events });
  return state;
};
const memory = () => { const kept = new Map<string, string>(); return { getItem: (k: string) => kept.get(k) ?? null, setItem: (k: string, v: string) => void kept.set(k, v) }; };

test('frames are kept as images with their time, flow and page; a new run starts without', () => {
  const state = run([shot(10), shot(20, 'b', { page: 'p2' }), { type: 'filmstripFrame', page: 'p1', dropped: true, startMs: 30, flowId: 'f' }]);
  assert.deepEqual(state.film.frames.map((f) => [f.at, f.page, f.src, f.flowId, !!f.dropped]), [
    [10, 'p1', 'data:image/jpeg;base64,img10', 'f', false], [20, 'p2', 'data:image/jpeg;base64,b', 'f', false], [30, 'p1', '', 'f', true],
  ]);
  assert.equal(state.film.chars, 'img10'.length + 1);
  // A frame without an image or a time is no frame.
  applyAction(state, { type: 'events', events: [shot(40, ''), { type: 'filmstripFrame', image: 'x' } as unknown as EngineEvent] });
  assert.equal(state.film.frames.length, 3);
  applyAction(state, { type: 'reset', phase: '', agent: false });
  assert.deepEqual(state.film, emptyFilm());
});

test('the window keeps frames up to its budget and says so', () => {
  const film = emptyFilm();
  for (let i = 0; i < MAX_FILM_FRAMES + 5; i++) addFilmFrame(film, { type: 'filmstripFrame', startMs: i, image: 'x' });
  assert.equal(film.frames.length, MAX_FILM_FRAMES);
  assert.equal(film.cut, true);
  const big = emptyFilm();
  const image = 'y'.repeat(MAX_FILM_CHARS / 2 - 10);
  for (let i = 0; i < 3; i++) addFilmFrame(big, { type: 'filmstripFrame', startMs: i, image });
  assert.equal(big.frames.length, 2);
  assert.equal(big.cut, true);
  // The engine's marker still comes through: it is no image.
  addFilmFrame(big, { type: 'filmstripFrame', startMs: 9, dropped: true });
  assert.equal(big.frames.at(-1)?.dropped, true);
});

test('a transaction shows its flow’s frames during it and the one the page showed as it started', () => {
  const frames = run([shot(5), shot(12), shot(50, 'late'), shot(30, 'other', { flowId: 'g' }), shot(20), shot(200)]).film.frames;
  const byFlow = filmByFlow(frames);
  assert.deepEqual(byFlow.get('f')!.map((f) => f.at), [5, 12, 20, 50, 200], 'in time order, however they came');
  const { frames: shown, dropped } = groupFilm(byFlow.get('f'), { flowId: 'f', start: 10, span: 45 });
  assert.deepEqual(shown.map((f) => f.at), [5, 12, 20, 50]);
  assert.equal(dropped, false);
  assert.deepEqual(groupFilm(byFlow.get('g'), { flowId: 'g', start: 10, span: 45 }).frames.map((f) => f.at), [30]);
  assert.deepEqual(groupFilm(undefined, { flowId: 'h', start: 0, span: 1 }), { frames: [], after: null, dropped: false });
  // The engine stopped sending frames of the flow before the transaction ended.
  const cut = filmByFlow(run([shot(5), { type: 'filmstripFrame', dropped: true, startMs: 30, flowId: 'f' }]).film.frames);
  assert.equal(groupFilm(cut.get('f'), { flowId: 'f', start: 10, span: 45 }).dropped, true);
  assert.equal(groupFilm(cut.get('f'), { flowId: 'f', start: 0, span: 10 }).dropped, false);
});

test('a transaction’s strip ends with what the page painted after its end, before the next began', () => {
  const axis = { flowId: 'f', start: 10, span: 40 };
  const of = (...at: number[]) => filmByFlow(run(at.map((t) => shot(t))).film.frames).get('f');
  // Only asked for with when the next group starts.
  assert.equal(groupFilm(of(20, 55), axis).after, null);
  assert.equal(groupFilm(of(20, 55), axis).frames.length, 1);
  // The last painted before the next group started; the next group's own frames are not it.
  assert.equal(groupFilm(of(20, 53, 58, 75), axis, 70).after?.at, 58);
  // Nothing before it started: one within a few ms of its start (it reached bt after).
  assert.equal(groupFilm(of(20, 72, 90), axis, 70).after?.at, 72);
  assert.equal(groupFilm(of(20, 85), axis, 70).after, null);
  // No next group: up to AFTER_END_MS.
  assert.equal(groupFilm(of(20, 60, 290, 400), axis, null).after?.at, 290);
  // Nothing after the end.
  assert.equal(groupFilm(of(20, 45), axis, 70).after, null);
  // nextStart: the earliest group of the same flow from the end on.
  const g = (flowId: string, start: number, span = 10) => ({ flowId, start, span, timed: true });
  const groups = [g('f', 10, 40), g('f', 30, 5), g('g', 55), g('f', 80), g('f', 60)];
  assert.equal(nextStart(groups, groups[0]), 60);
  assert.equal(nextStart(groups, groups[3]), null);
});

test('the frame at a time is the last one presented at or before it', () => {
  const frames = [5, 12, 20].map((at) => ({ at }) as FilmFrame);
  assert.equal(frameAt(frames, 4), null);
  assert.equal(frameAt(frames, 5)?.at, 5);
  assert.equal(frameAt(frames, 19.9)?.at, 12);
  assert.equal(frameAt(frames, 1000)?.at, 20);
  assert.equal(frameAt([], 1), null);
});

test('the strip has as many thumbnails as fit, each the page at the end of its part of the axis', () => {
  const frames = [0, 120, 130, 900].map((at) => ({ at, src: `s${at}`, width: 480, height: 270 }) as FilmFrame);
  // 40 px high at 16:9: 71 px thumbnails, 4 in 300 px.
  const cells = stripCells(frames, { flowId: null, start: 0, span: 1000 }, 300, 40);
  assert.deepEqual(cells.map((c) => [c.at, c.frame?.at, c.changed]), [[250, 130, true], [500, 130, false], [750, 130, false], [1000, 900, true]]);
  assert.equal(cells[1].left, 75);
  assert.equal(stripCells([], { flowId: null, start: 0, span: 10 }, 10, 40).length, 1, 'one cell however narrow');
  assert.equal(offsetText(250), '+250 ms');
  assert.equal(offsetText(1250), '+1.25 s');
});

test('frames go to the detached window, unlike the flows’ inputs', () => {
  const state = run([shot(10)]);
  assert.equal(lightState(state).film.frames.length, 1);
  const action = lightAction({ type: 'events', events: [shot(11)] });
  assert.equal(action.type === 'events' && action.events[0].type, 'filmstripFrame');
});

test('the filmstrip is off unless chosen, kept for the next validation, and only for browser flows', () => {
  const store = memory();
  assert.equal(readOptions(store).filmstrip, false);
  storeOptions(store, { onError: 'continue', thinkTime: false, headed: false, viewport: '', filmstrip: true });
  assert.equal(store.getItem('bt-validate-filmstrip'), 'on');
  assert.equal(readOptions(store).filmstrip, true);
  const chosen = readOptions(store);
  assert.equal(runOptions(chosen, true).filmstrip, true);
  assert.equal(runOptions(chosen, false).filmstrip, false, 'no --filmstrip without a browser flow');
  assert.equal(emptyValidation().options.filmstrip, false);
  // A window from before the option sends options without it.
  assert.equal(isCommand({ type: 'options', session: 1, options: { onError: 'stop', thinkTime: false, headed: false, viewport: '' } }), true);
  assert.equal(isCommand({ type: 'options', session: 1, options: { onError: 'stop', thinkTime: false, headed: false, viewport: '', filmstrip: 'yes' } }), false);
});

test('the preview’s browser validation has frames only with the option', () => {
  const without = validationEvents({ requests: 3, stopOnError: false, thinkTime: false, browser: true });
  assert.equal(without.some((e) => e.type === 'filmstripFrame'), false);
  const events = validationEvents({ requests: 3, stopOnError: false, thinkTime: false, browser: true, filmstrip: true });
  const frames = events.filter((e) => e.type === 'filmstripFrame');
  assert.ok(frames.length >= 5, `${frames.length} frames`);
  assert.ok(frames.every((f) => f.type === 'filmstripFrame' && f.flowId && typeof f.image === 'string' && f.image.length > 100));
});

test('the filmstrip size: a stored value or the default, and the size button cycles them', async () => {
  const { DEFAULT_FILM_SIZE, FILM_SIZES, filmSizeOf, nextFilmSize, parseFilmSize } = await import('../src/lib/filmstrip-size.ts');
  assert.equal(parseFilmSize(null), DEFAULT_FILM_SIZE);
  assert.equal(parseFilmSize('huge'), DEFAULT_FILM_SIZE);
  assert.equal(parseFilmSize('large'), 'large');
  assert.deepEqual(FILM_SIZES.map((s) => s.value), ['small', 'medium', 'large']);
  assert.equal(filmSizeOf('small').strip, 40, 'small is the strip as it was');
  assert.equal(filmSizeOf('small').layout, 'axis');
  assert.deepEqual([filmSizeOf('medium').layout, filmSizeOf('large').layout], ['frames', 'frames'], 'larger: each frame, not a strip on the axis');
  // The largest preview shows the engine's frames (at most 480 px) at their own size.
  assert.equal(Math.max(...FILM_SIZES.map((s) => s.preview)), 480);
  assert.ok(FILM_SIZES.every((s, i) => i === 0 || s.strip > FILM_SIZES[i - 1].strip));
  assert.equal(nextFilmSize('small'), 'medium');
  assert.equal(nextFilmSize('large'), 'small');
});
