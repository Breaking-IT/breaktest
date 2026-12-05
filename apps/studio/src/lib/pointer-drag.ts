/** Follows a drag that starts with `event` (the main button on a divider): `move` gets how far
 * the pointer is from where it went down, until the button is released or the capture is lost. */
export function drag(event: PointerEvent, move: (dx: number, dy: number) => void) {
  if (event.button !== 0) return;
  event.preventDefault();
  const target = event.currentTarget as HTMLElement;
  const startX = event.clientX, startY = event.clientY;
  target.setPointerCapture(event.pointerId);
  const update = (e: PointerEvent) => move(e.clientX - startX, e.clientY - startY);
  const finish = () => {
    target.removeEventListener("pointermove", update);
    target.removeEventListener("lostpointercapture", finish);
    target.removeEventListener("pointerup", release);
    target.removeEventListener("pointercancel", release);
  };
  const release = (e: PointerEvent) => { if (target.hasPointerCapture(e.pointerId)) target.releasePointerCapture(e.pointerId); finish(); };
  target.addEventListener("pointermove", update);
  target.addEventListener("lostpointercapture", finish);
  target.addEventListener("pointerup", release);
  target.addEventListener("pointercancel", release);
}
