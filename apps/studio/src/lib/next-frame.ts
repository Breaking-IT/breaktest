/** Longest wait for a frame: the system holds frames back while a window is covered or not in front. */
const FALLBACK_MS = 250;

/** Runs `draw` at the next animation frame, or soon after when none comes. Returns its cancel. */
export function nextFrame(draw: () => void): () => void {
  const cancel = () => { cancelAnimationFrame(frame); clearTimeout(timer); };
  const run = () => { cancel(); draw(); };
  const frame = requestAnimationFrame(run);
  const timer = setTimeout(run, FALLBACK_MS);
  return cancel;
}
