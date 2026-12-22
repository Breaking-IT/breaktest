import { indentWidth } from "./editor-files.ts";

/** Load the parser only when explicitly formatting a script. */
export async function formatFile(source: string, cursorOffset: number) {
  const [{ formatWithCursor }, typescript, estree] = await Promise.all([
    import("prettier/standalone"), import("prettier/plugins/typescript"), import("prettier/plugins/estree"),
  ]);
  return formatWithCursor(source, {
    parser: "typescript", plugins: [typescript.default, estree.default], cursorOffset,
    tabWidth: indentWidth(source), useTabs: /^\t/m.test(source), printWidth: 100,
  });
}
