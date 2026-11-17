/** The `breaktest.config.ts` of a new project: a name and one default profile, and nothing
 * else. Flows come from an import or are written in the code; the first HAR import also gives
 * the profile its address. */
export function newTypeScriptProject(name: string): string {
  return `import { defineProject } from "breaktest";

export default defineProject({
    name: ${JSON.stringify(name || "New test")},
    profiles: { local: { default: true } },
    tests: {},
});
`;
}
