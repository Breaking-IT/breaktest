// How large Studio draws validation filmstrips (Studio settings, and the size button on each
// strip). Small: a strip on the waterfall's time axis, as many thumbnails as fit. Medium and
// large: each frame the page presented, in a row across the list that scrolls, with its time
// (a strip on the axis would fit only a few that large). And the width of the page shown
// beside the pointer. The engine captures frames up to 480 pixels, so the largest preview shows them at
// their own size. Kept between sessions; the detached validation window follows a change.
import { readable, type Readable } from "svelte/store";

export type FilmSize = "small" | "medium" | "large";
export type FilmLayout = "axis" | "frames";
export const FILM_SIZES: readonly { value: FilmSize; label: string; layout: FilmLayout; strip: number; preview: number; text: string }[] = [
  { value: "small", label: "Small", layout: "axis", strip: 40, preview: 320, text: "Small · a strip on the waterfall's time axis" },
  { value: "medium", label: "Medium", layout: "frames", strip: 80, preview: 400, text: "Medium · each frame, 80 px high, with its time" },
  { value: "large", label: "Large", layout: "frames", strip: 140, preview: 480, text: "Large · each frame, 140 px high, with its time" },
];
export const DEFAULT_FILM_SIZE: FilmSize = "small";
const KEY = "bt-filmstrip-size";

/** A stored value as a size: the default for anything else. */
export const parseFilmSize = (value: string | null | undefined): FilmSize =>
  FILM_SIZES.some((s) => s.value === value) ? (value as FilmSize) : DEFAULT_FILM_SIZE;
/** The strip and preview sizes of `size`. */
export const filmSizeOf = (size: FilmSize) => FILM_SIZES.find((s) => s.value === size) ?? FILM_SIZES[0];
/** The size after `size`, the smallest after the largest (the strip's size button). */
export const nextFilmSize = (size: FilmSize): FilmSize => FILM_SIZES[(FILM_SIZES.findIndex((s) => s.value === size) + 1) % FILM_SIZES.length].value;

const stored = (): FilmSize => { try { return parseFilmSize(localStorage.getItem(KEY)); } catch { return DEFAULT_FILM_SIZE; } };
let setLocal: (size: FilmSize) => void = () => {};
/** The size in use: this window's choice, or another window's (the `storage` event). */
export const filmSize: Readable<FilmSize> = readable<FilmSize>(stored(), (set) => {
  setLocal = set;
  const changed = (event: StorageEvent) => { if (event.key === KEY) set(parseFilmSize(event.newValue)); };
  window.addEventListener("storage", changed);
  return () => { window.removeEventListener("storage", changed); setLocal = () => {}; };
});
export function setFilmSize(size: FilmSize): void {
  try { localStorage.setItem(KEY, size); } catch { /* this session only */ }
  setLocal(size);
}
