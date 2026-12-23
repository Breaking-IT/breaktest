export type Point = { x: number; y: number };
export const worldView = { x: 0, y: 0, zoom: 1 };

// Coordinates in the offline map's 900 × 375 modified Kavrayskiy VII projection.
export function project({ lon, lat }: { lon: number; lat: number }): Point {
  return {
    x: 450 + 2.49 * lon * Math.sqrt(1 - 3 * (lat / 180) ** 2),
    y: (87 - lat) * 2.55,
  };
}

export function constrain(x: number, y: number, zoom: number) {
  return {
    x: Math.max(0, Math.min(x, 900 - 900 / zoom)),
    y: Math.max(0, Math.min(y, 375 - 375 / zoom)),
    zoom,
  };
}

// Anchor is a fraction of the visible viewport, independent of pixel density.
export function zoomAt(view: typeof worldView, factor: number, anchor: Point) {
  const zoom = Math.min(16, Math.max(1, view.zoom * factor));
  const delta = 1 / view.zoom - 1 / zoom;
  return constrain(view.x + anchor.x * 900 * delta, view.y + anchor.y * 375 * delta, zoom);
}
