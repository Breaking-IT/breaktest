// The declaration texts of the language service, inlined at build time: the host module
// "breaktest" (packages/breaktest, with the Playwright types of browser flows) and the ES2022 standard library of the bundled compiler, without
// the DOM. Only the worker (or the main-thread fallback) imports this; tests read the same files
// from disk (tests/support/declarations.ts).
import breaktest from "../../../../packages/breaktest/index.d.ts?raw";
import native from "../../../../packages/breaktest/native.d.ts?raw";
import playwright from "../../../../packages/breaktest/playwright.d.ts?raw";
import expect from "../../../../packages/breaktest/expect.d.ts?raw";
import type { Declarations } from "./ts-service.ts";

const raw = import.meta.glob(
  [
    "/node_modules/typescript/lib/lib.{es5,es2015*,es2016*,es2017*,es2018*,es2019*,es2020*,es2021*,es2022*,decorators*}.d.ts",
    "!/node_modules/typescript/lib/lib.*.full.d.ts",
  ],
  { query: "?raw", import: "default", eager: true },
) as Record<string, string>;

export const declarations: Declarations = {
  libs: Object.fromEntries(Object.entries(raw).map(([path, text]) => [path.slice(path.lastIndexOf("/") + 1), text])),
  breaktest,
  native,
  playwright,
  expect,
};
