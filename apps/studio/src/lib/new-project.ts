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
