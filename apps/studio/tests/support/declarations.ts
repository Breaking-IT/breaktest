// The declaration texts the language service needs, read from disk (the app imports them with `?raw`).
import { readFileSync, readdirSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join } from "node:path";
import type { Declarations } from "../../src/lib/ts-service.ts";

const require = createRequire(import.meta.url);
const libDir = join(dirname(require.resolve("typescript")), "");
const packages = new URL("../../../../packages/breaktest/", import.meta.url);

export function diskDeclarations(): Declarations {
  const libs: Record<string, string> = {};
  for (const name of readdirSync(libDir)) {
    if (/^lib\.(es5|es201[5-9][\w.]*|es202[0-2][\w.]*|decorators[\w.]*)\.d\.ts$/.test(name) && !/\.full\./.test(name)) libs[name] = readFileSync(join(libDir, name), "utf8");
  }
  return {
    libs,
    breaktest: readFileSync(new URL("index.d.ts", packages), "utf8"),
    native: readFileSync(new URL("native.d.ts", packages), "utf8"),
    playwright: readFileSync(new URL("playwright.d.ts", packages), "utf8"),
    expect: readFileSync(new URL("expect.d.ts", packages), "utf8"),
  };
}
