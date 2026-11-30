// The active tab can still own keyboard focus immediately after switching panes.
export function isFindShortcut(e: KeyboardEvent) {
  return (e.ctrlKey || e.metaKey) && !e.shiftKey && !e.altKey && e.key.toLowerCase() === "f";
}

/** Opens the search of the part of the window that has the keys: the nearest element with
 * `data-local-find` around them, else `fallback` (a window's own search). */
export function openLocalFind(e: KeyboardEvent, fallback: Element | null = null) {
  if (!isFindShortcut(e) || !(e.target instanceof Element)) return false;
  const target = e.target;
  const tab = target.closest('[role="tab"][aria-controls]');
  const panel = tab && document.getElementById(tab.getAttribute("aria-controls")!);
  const scope = panel?.querySelector("[data-local-find]") ?? target.closest("[data-local-find]") ?? panel?.closest("[data-local-find]") ?? fallback;
  if (!scope) return false;
  e.preventDefault();
  e.stopPropagation();
  scope.dispatchEvent(new Event("studio-find"));
  return true;
}
