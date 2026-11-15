/** The files of a new project: a manifest, and one flow with a real request as a head start. */
export function newProjectFiles(name: string): { manifest: string; flow: string } {
  const flow = "name: Main\nsteps:\n  - request:\n      path: /\n";
  const manifest = `version: 3
name: ${JSON.stringify(name || "New test")}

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
