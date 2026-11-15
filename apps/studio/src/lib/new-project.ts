/** The files of a new project: a manifest, and one flow with a real request as a head start. */
export function newProjectFiles(name: string): { manifest: string; flow: string } {
  const flow = "name: Main\nsteps:\n  - request:\n      name: Home\n      path: /\n";
  const manifest = `version: 2
name: ${JSON.stringify(name || "New test")}

# Environments. A test picks one; validation uses the default one.
profiles:
  local:
    default: true
    variables:
      baseUrl: http://localhost

defaults:
  http:
    baseUrl: \${baseUrl}
  headers:
    User-Agent: BreakTest
    Accept: "*/*"
    Accept-Encoding: gzip, deflate, br

# Tests: how many users run which flow (flows/*.yaml).
tests:
  load:
    workloads:
      - {flow: main, users: 1, iterations: 1}
`;
  return { manifest, flow };
}
