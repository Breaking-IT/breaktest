/** The files of a new YAML project: a manifest that includes its `flows/` folder, and one flow with
 * a real request as a head start. The shared folders are added to `include` when their first
 * file is made (an entry that matches no file is a warning). Studio creates TypeScript projects
 * (`newTypeScriptProject`); this is the legacy form, kept for tests and the plan fixtures. */
export function newProjectFiles(name: string): { manifest: string; flow: string } {
  const flow = "name: Main\nsteps:\n  - request:\n      path: /\n";
  const manifest = `version: 3
name: ${JSON.stringify(name || "New test")}
# The files of this project: every YAML file in these folders. Other files are not read.
include: [flows/]

# Tests: how many users run which flow (flows/*.yaml), and for how long.
tests:
  load:
    duration: 1m
    flows:
      - {flow: main, loops: 1}

# Environments. A test picks one; validation uses the default one.
profiles:
  local:
    default: true
    variables:
      baseUrl: http://localhost
    http:
      baseUrl: \${baseUrl}
    headers:
      User-Agent: BreakTest
      Accept: "*/*"
      Accept-Encoding: gzip, deflate, br
`;
  return { manifest, flow };
}

/** The `breaktest.config.ts` of a new project, in the style the recorder writes: one flow with a
 * request as a head start, one default profile with a base URL, and one test that runs the
 * flow. A TypeScript project is this one file; more flows and files are added by importing. */
export function newTypeScriptProject(name: string): string {
  return `import { defineProject, flow } from "breaktest";

export const main = flow({ name: "Main" }, async (vu) => {
    await vu.get("/");
});

export default defineProject({
    name: ${JSON.stringify(name || "New test")},
    profiles: { local: { default: true, http: { baseUrl: "http://localhost" } } },
    tests: { load: { duration: "1m", flows: [{ flow: main, loops: 1 }] } },
});
`;
}
