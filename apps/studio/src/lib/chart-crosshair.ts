import { writable } from "svelte/store";

const key = "bt-shared-crosshair";
export const sharedCrosshair = writable(localStorage.getItem(key) !== "false");

export function setSharedCrosshair(enabled: boolean) {
  localStorage.setItem(key, String(enabled));
  sharedCrosshair.set(enabled);
}

// Each dashboard shares elapsed time and relative plot height across its own axes.
export const createChartCursor = () => writable<{time:number; heightFraction:number} | null>(null);
