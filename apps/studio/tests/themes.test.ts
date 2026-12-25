import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { savedTheme, themes } from "../src/lib/themes.ts";

const read = (path: string) => readFileSync(new URL(path, import.meta.url), "utf8");
const css = read("../src/app.css");

function palette(theme: string): Record<string, string> {
  const block = css.match(new RegExp(`:root\\[data-theme="${theme}"\\] \\{([^}]*)\\}`))?.[1];
  assert.ok(block, `app.css has no palette for ${theme}`);
  // Dark's own block only adds to :root, which holds its palette.
  const colors = theme === "dark" ? css.match(/^:root \{([^}]*)\}/m)![1] + block : block;
  return Object.fromEntries([...colors.matchAll(/--([\w-]+): (#[0-9a-f]{6});/g)].map(match => [match[1], match[2]]));
}

function luminance(hex: string) {
  const [r, g, b] = [1, 3, 5].map(at => parseInt(hex.slice(at, at + 2), 16) / 255)
    .map(value => value <= 0.04045 ? value / 12.92 : ((value + 0.055) / 1.055) ** 2.4);
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

function contrast(a: string, b: string) {
  const [low, high] = [luminance(a), luminance(b)].sort((x, y) => x - y);
  return (high + 0.05) / (low + 0.05);
}

test("the application menu offers the same themes as the settings, in the same order", () => {
  const menu = [...read("../src-tauri/src/menu.rs").matchAll(/^    \("theme-(\w+)", "/gm)].map(match => match[1]);
  assert.deepEqual(menu, themes.map(theme => theme.value));
});

test("every named theme sets the same colours", () => {
  const expected = Object.keys(palette("light")).sort();
  for (const { value } of themes) if (value !== "system")
    // These are optional and fall back to the accent.
    assert.deepEqual(Object.keys(palette(value)).filter(name => !["button", "button-text"].includes(name)).sort(), expected, value);
});

test("text in Dark, Graphite and Lichen is readable on every surface", () => {
  for (const theme of ["dark", "graphite", "lichen"]) {
    const colors = palette(theme);
    for (const surface of ["bg", "panel", "raised", "select"])
      for (const text of ["text", "dim", "accent", "ok", "variable", "warn", "bad"]) {
        const ratio = contrast(colors[text], colors[surface]);
        assert.ok(ratio >= 4.5, `${theme}: ${text} on ${surface} is ${ratio.toFixed(2)}`);
      }
    assert.ok(contrast(colors["accent-text"], colors.accent) >= 4.5, `${theme}: accent-text on accent`);
    if (colors.button) assert.ok(contrast(colors["button-text"], colors.button) >= 4.5, `${theme}: button-text on button`);
  }
});

test("Dark is used until a theme is chosen, and System only when it is", () => {
  let stored: string | null = null;
  const before = Object.getOwnPropertyDescriptor(globalThis, "localStorage");
  Object.defineProperty(globalThis, "localStorage", { configurable: true, value: { getItem: () => stored } });
  try {
    assert.equal(savedTheme(), "dark");
    stored = "evergreen"; // removed
    assert.equal(savedTheme(), "dark");
    stored = "system";
    assert.equal(savedTheme(), "system");
  } finally {
    if (before) Object.defineProperty(globalThis, "localStorage", before);
    else delete (globalThis as { localStorage?: unknown }).localStorage;
  }
});
