import starter from "../../../../packages/breaktest/templates/starter.json" with { type: "json" };

export const starterFlow = starter.flow;
export function newTypeScriptProject(name: string): string {
  return starter.config.replace("__NAME__", () =>
    JSON.stringify(name || "New test"),
  );
}
export function newSingleFileProject(name: string): string {
  return newTypeScriptProject(name).replace(
    'import main from "./flows/main";',
    starterFlow.replace("export default flow(", "export const main = flow("),
  );
}

/** A flow id as an identifier, as the importer exports it: `recorded-shop` is `recordedShop`. */
function flowExport(id: string): string {
  const name = id.replace(/[^A-Za-z0-9_$]+(.)?/g, (_, c: string | undefined) => (c ?? "").toUpperCase());
  const first = name.charAt(0).toLowerCase() + name.slice(1);
  return /^[0-9]/.test(first) ? `_${first}` : first || "recorded";
}

/** A project as a recording import writes it, for the browser preview: `breaktest.config.ts`
 * that imports the flow module `flows/<id>.ts` and runs it in a test named after it. */
export function importedProject(name: string, id: string): { config: string; flow: string } {
  const exported = flowExport(id);
  const test = /^[A-Za-z_$][A-Za-z0-9_$]*$/.test(id) ? id : JSON.stringify(id);
  const config = `import { defineProject } from "breaktest";
import { ${exported} } from "./flows/${id}";

export default defineProject({
    name: ${JSON.stringify(name || "Recording")},
    profiles: { recorded: { default: true, http: { baseUrl: "http://localhost" } } },
    tests: {
        ${test}: {
            duration: "1m",
            flows: [
                {
                    flow: ${exported},
                    loops: 1,
                },
            ],
        },
    },
});
`;
  const flow = `// Imported from the HAR recording.
import { flow } from "breaktest";

export const ${exported} = flow({ name: ${JSON.stringify(name || "Recording")} }, async (vu) => {
    await vu.get("/");
});
`;
  return { config, flow };
}
