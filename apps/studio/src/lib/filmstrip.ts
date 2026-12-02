// The filmstrip of a validation (`bt validate --filmstrip`): what each browser flow's pages showed
// as it ran. The engine sends a `filmstripFrame` event each time a page presented a frame that
// differs from the one before (at most 10 a second and 600 per flow, then one `dropped`
// marker), with `startMs` on the clock of the samples' own `startMs`: the frame at a time on a
// transaction's waterfall is what the page showed then.
//
// The window keeps the frames of a run up to a budget (MAX_FILM_FRAMES, MAX_FILM_CHARS of base64)
// and says when it stopped (`filmCut`). Frames are pixels of the page, as a transaction's
// screenshot is, not text a flow was given: they go to the detached window with the light state.

export type FilmFrame = {
  /** When the page presented it, on the clock of the samples' `startMs`. */
  at: number;
  /** The flow it is of (two flows of a run each have their own pages). */
  flowId: string | null;
  /** The page of the flow (`p1`, `p2` for a popup), as the request ids name it. */
  page: string;
  /** The JPEG as an image's `src` (a `data:` URL); "" on a `dropped` marker. */
  src: string;
  width: number;
  height: number;
  /** A marker, not a frame: the engine showed no more of this flow's frames. */
  dropped?: boolean;
};

/** What a run keeps: the frames in the order they came, the characters of their images, and
 * whether the window stopped keeping them (its budget ran out). */
export type Film = { frames: FilmFrame[]; chars: number; cut: boolean };

/** Frames a window keeps of a run (the engine sends at most 600 per flow). */
export const MAX_FILM_FRAMES = 3000;
/** Characters of base64 a window keeps of a run's frames: about 30 MB of JPEG. */
export const MAX_FILM_CHARS = 40_000_000;

export const emptyFilm = (): Film => ({ frames: [], chars: 0, cut: false });

type FrameEvent = { type: string; startMs?: number; flowId?: string; page?: unknown; image?: unknown; width?: unknown; height?: unknown; dropped?: unknown };

/** Takes a `filmstripFrame` event into `film`, within its budget. */
export function addFilmFrame(film: Film, event: FrameEvent): void {
  const at = typeof event.startMs === "number" && Number.isFinite(event.startMs) ? event.startMs : null;
  if (at === null) return;
  const frame: FilmFrame = { at, flowId: event.flowId ?? null, page: typeof event.page === "string" ? event.page : "", src: "", width: 0, height: 0 };
  if (event.dropped === true) frame.dropped = true;
  else {
    if (typeof event.image !== "string" || !event.image) return;
    if (film.frames.length >= MAX_FILM_FRAMES || film.chars + event.image.length > MAX_FILM_CHARS) { film.cut = true; return; }
    frame.src = `data:image/jpeg;base64,${event.image}`;
    frame.width = typeof event.width === "number" ? event.width : 0;
    frame.height = typeof event.height === "number" ? event.height : 0;
    film.chars += event.image.length;
  }
  film.frames.push(frame);
}

/** A group of the waterfall on its time axis: from `start`, `span` milliseconds long. */
export type FilmAxis = { flowId: string | null; start: number; span: number };

/** Each flow's frames in time order (markers included), by flow id: worked out once for all
 * the groups of the list. */
export function filmByFlow(frames: readonly FilmFrame[]): Map<string | null, FilmFrame[]> {
  const byFlow = new Map<string | null, FilmFrame[]>();
  for (const frame of frames) {
    const list = byFlow.get(frame.flowId);
    if (list) list.push(frame); else byFlow.set(frame.flowId, [frame]);
  }
  // A popup's frames come between the first page's: they arrive about in order.
  for (const list of byFlow.values()) list.sort((a, b) => a.at - b.at);
  return byFlow;
}

/** How long after a group's end its strip looks for what the page painted then. */
export const AFTER_END_MS = 250;
/** How far into the next group of its flow, when nothing came before it started: a frame the
 * page presented just before that group started can reach bt a few milliseconds after, and the
 * next page's first frame takes longer. */
export const AFTER_NEXT_MS = 10;

/** The frames of a waterfall group, in time order, from its flow's (`filmByFlow`): those
 * presented during it, and the last one before it (what the page showed as it started).
 * `after`, with `next` given (when the next group of the flow starts, null for none): what the
 * page painted once the group's last step was done, as the transaction's screenshot (taken
 * after its end) shows it. A step that ends as an element is in the page ends a frame or two
 * before the browser paints it. That is the last frame after its end, up to AFTER_END_MS and
 * before `next`, else the first within AFTER_NEXT_MS after `next`. `dropped`: the engine showed
 * no more frames of the flow from a time before the group's end. */
export function groupFilm(flowFrames: readonly FilmFrame[] | undefined, axis: FilmAxis, next?: number | null): { frames: FilmFrame[]; after: FilmFrame | null; dropped: boolean } {
  if (!flowFrames?.length) return { frames: [], after: null, dropped: false };
  const end = axis.start + axis.span;
  const until = next === undefined ? end : Math.min(end + AFTER_END_MS, next === null ? Infinity : next + AFTER_NEXT_MS);
  const shown: FilmFrame[] = [];
  let before: FilmFrame | null = null, after: FilmFrame | null = null, dropped = false;
  for (let i = 0; i < flowFrames.length && flowFrames[i].at <= until; i++) {
    const frame = flowFrames[i];
    if (frame.dropped) { if (frame.at <= end) dropped = true; }
    else if (frame.at > end) {
      if (next == null || frame.at < next || !after) after = frame;
      if (next != null && frame.at >= next) break;
    }
    else if (frame.at < axis.start) before = frame;
    else shown.push(frame);
  }
  return { frames: before ? [before, ...shown] : shown, after, dropped };
}

/** When the next group of `group`'s flow starts, of `groups` (a waterfall's): the earliest
 * start, at or after `group`'s end, of a timed group of the same flow; null when none does. */
export function nextStart(groups: readonly { flowId?: string; start: number; span: number; timed: boolean }[], group: { flowId?: string; start: number; span: number }): number | null {
  const end = group.start + group.span;
  let next: number | null = null;
  for (const other of groups) {
    if (other === group || !other.timed || (other.flowId ?? null) !== (group.flowId ?? null) || other.start < end) continue;
    if (next === null || other.start < next) next = other.start;
  }
  return next;
}

/** The frame the page showed at `t`: the last one presented at or before it, or null before
 * the first. `frames` in time order. */
export function frameAt(frames: readonly FilmFrame[], t: number): FilmFrame | null {
  let low = 0, high = frames.length - 1, found = -1;
  while (low <= high) {
    const mid = (low + high) >> 1;
    if (frames[mid].at <= t) { found = mid; low = mid + 1; } else high = mid - 1;
  }
  return found >= 0 ? frames[found] : null;
}

/** The strip's cells across `width` pixels of the time axis: as many thumbnails `height` high
 * as fit, each showing what the page showed at the end of its part of the axis (`at`, in ms
 * from the start), as WebPageTest's filmstrip does; `changed` where it differs from the cell
 * before. */
export function stripCells(frames: readonly FilmFrame[], axis: FilmAxis, width: number, height: number): { left: number; width: number; at: number; frame: FilmFrame | null; changed: boolean }[] {
  const sized = frames.find((f) => f.width > 0 && f.height > 0);
  const thumb = Math.max(16, Math.round(height * (sized ? sized.width / sized.height : 16 / 9)));
  const count = Math.max(1, Math.floor(width / (thumb + 2)));
  const cell = width / count;
  const cells = [];
  let previous: FilmFrame | null = null;
  for (let i = 0; i < count; i++) {
    const at = ((i + 1) / count) * axis.span;
    const frame = frameAt(frames, axis.start + at);
    cells.push({ left: i * cell, width: cell, at, frame, changed: !!frame && frame !== previous });
    previous = frame;
  }
  return cells;
}

/** A time on a group's axis, as the list writes it. */
export const offsetText = (ms: number): string => (ms >= 1000 ? `+${(ms / 1000).toFixed(2)} s` : `+${Math.round(ms)} ms`);
