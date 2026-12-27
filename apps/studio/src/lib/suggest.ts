// Suggestions under a text field, in place of the browser's own list: `use:suggest={names}`.
// The field keeps any text. The list only helps to fill it in.
import { moveIndex, placeList, suggestions } from "./dropdown.ts";

export function suggest(input: HTMLInputElement, names: readonly string[] | undefined) {
  let list: HTMLDivElement | undefined;
  let shown: string[] = [];
  let active = -1;
  // Text set by a script fires no change event, so a picked suggestion reports its own.
  let picked = false;
  const id = `suggest-${Math.random().toString(36).slice(2, 10)}`;

  function describe() {
    const on = !!names?.length;
    for (const [key, value] of Object.entries({
      role: "combobox",
      autocomplete: "off",
      "aria-autocomplete": "list",
      "aria-haspopup": "listbox",
      "aria-expanded": String(!!list),
      "aria-controls": list && id,
      "aria-activedescendant": list && active >= 0 ? `${id}-${active}` : undefined,
    })) {
      if (on && value !== undefined) input.setAttribute(key, value);
      else input.removeAttribute(key);
    }
  }
  function close() {
    if (!list) return;
    list.remove();
    list = undefined;
    active = -1;
    removeEventListener("scroll", scrolled, true);
    removeEventListener("resize", close);
    describe();
  }
  function scrolled(event: Event) {
    if (event.target instanceof Node && list?.contains(event.target)) return;
    const box = input.getBoundingClientRect();
    if (box.bottom < 0 || box.top > innerHeight) close();
    else position();
  }
  function position() {
    if (!list) return;
    const anchor = input.getBoundingClientRect();
    Object.assign(list.style, { maxHeight: "none", minWidth: `${anchor.width}px` });
    const place = placeList(anchor, list.scrollHeight + 2, list.offsetWidth, { width: innerWidth, height: innerHeight });
    Object.assign(list.style, {
      top: `${place.top}px`,
      left: `${place.left}px`,
      maxHeight: `${place.maxHeight}px`,
      minWidth: `${place.minWidth}px`,
    });
  }
  function mark(index: number, scroll = true) {
    active = index;
    [...(list?.children ?? [])].forEach((row, i) => {
      row.classList.toggle("active", i === index);
      row.setAttribute("aria-selected", String(i === index));
      if (i === index && scroll) row.scrollIntoView({ block: "nearest" });
    });
    describe();
  }
  /** `query` is what to look for: nothing when the list is opened without typing. */
  function open(query: string) {
    shown = input.disabled || input.readOnly ? [] : suggestions(names ?? [], query);
    if (!shown.length) return close();
    if (!list) {
      list = document.createElement("div");
      list.className = "dropdown-list suggestions";
      list.id = id;
      list.setAttribute("role", "listbox");
      list.setAttribute("aria-label", "Suggestions");
      // The focus stays in the field, and a label around it does not get the click.
      list.addEventListener("mousedown", (event) => event.preventDefault());
      list.addEventListener("click", (event) => event.preventDefault());
      // Next to the field: outside a modal dialog the list could not be clicked.
      input.after(list);
      if ("showPopover" in list) {
        list.popover = "manual";
        list.showPopover();
      }
      addEventListener("scroll", scrolled, true);
      addEventListener("resize", close);
    }
    list.replaceChildren(
      ...shown.map((name, i) => {
        const row = document.createElement("div");
        row.id = `${id}-${i}`;
        row.className = "option";
        row.setAttribute("role", "option");
        const label = document.createElement("span");
        label.className = "label";
        label.textContent = name;
        row.append(label);
        row.addEventListener("mousemove", () => {
          if (active !== i) mark(i, false);
        });
        row.addEventListener("click", () => choose(i));
        return row;
      }),
    );
    list.scrollTop = 0;
    position();
    mark(query ? -1 : shown.indexOf(input.value));
  }
  function choose(index: number) {
    const name = shown[index];
    close();
    if (name === undefined || name === input.value) return;
    input.value = name;
    picked = true;
    input.dispatchEvent(new Event("input", { bubbles: true }));
  }
  function report() {
    if (!picked) return;
    picked = false;
    input.dispatchEvent(new Event("change", { bubbles: true }));
  }
  function keydown(event: KeyboardEvent) {
    if (event.isComposing) return;
    const { key } = event;
    if (["ArrowDown", "ArrowUp", "PageDown", "PageUp"].includes(key)) {
      if (!names?.length) return;
      event.preventDefault();
      if (!list) open("");
      else mark(moveIndex(shown.map((name) => ({ value: name, label: name })), active, key));
    } else if (list && key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      close();
    } else if (list && key === "Enter" && active >= 0) {
      event.preventDefault();
      event.stopPropagation();
      choose(active);
    } else if (key === "Enter") {
      close();
      report();
    } else if (list && key === "Tab" && active >= 0) choose(active);
  }
  const typed = (event: Event) => {
    if (!event.isTrusted) return;
    // In a `${…}` the field completes variables (input-complete.ts) instead.
    if (input.value.includes("${")) close();
    else open(input.value.trim());
  };
  const clicked = () => {
    if (!list) open("");
  };
  const changed = (event: Event) => {
    if (event.isTrusted) picked = false;
  };
  const left = () => {
    close();
    report();
  };
  const events = { keydown, input: typed, click: clicked, change: changed, blur: left };
  for (const [name, listener] of Object.entries(events)) input.addEventListener(name, listener as EventListener);
  describe();
  return {
    update(next: readonly string[] | undefined) {
      names = next;
      if (!names?.length) close();
      describe();
    },
    destroy() {
      close();
      for (const [name, listener] of Object.entries(events)) input.removeEventListener(name, listener as EventListener);
    },
  };
}
