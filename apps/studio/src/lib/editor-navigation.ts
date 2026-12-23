export type Place = { file: string; uid?: number };
export type Navigation = { places: Place[]; index: number };

export function visit(history: Navigation, place: Place): Navigation {
  const current = history.places[history.index];
  if (current?.file === place.file && current.uid === place.uid) return history;
  const places = [...history.places.slice(0, history.index + 1), place].slice(-100);
  return { places, index: places.length - 1 };
}
