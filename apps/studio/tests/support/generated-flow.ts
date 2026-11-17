// A generated flow file of about `lines` lines, in the shape of a recorded flow: transactions of
// requests with ids, headers, extractors and checks. Synthetic; no recording is involved.
export function generatedFlow(lines: number): string {
  const out: string[] = [`import { defineProject, flow } from "breaktest";`, ``, `export const recorded = flow({ name: "Recorded" }, async (vu) => {`];
  let n = 0;
  while (out.length < lines - 12) {
    out.push(`    await vu.transaction(${JSON.stringify(`Page ${n}`)}, async () => {`);
    for (let i = 0; i < 3 && out.length < lines - 12; i++, n++) {
      out.push(
        `        const r${n} = await vu.${i === 1 ? "post" : "get"}(${JSON.stringify(`/api/items/${n}`)}, {`,
        `            id: "req-${n}",`,
        `            name: ${JSON.stringify(`Item ${n}`)},`,
        `            headers: { Accept: "application/json", "Accept-Language": "en-GB,en;q=0.9", "Cache-Control": "no-cache", "X-Request": "${n}" },`,
        `            query: { page: "${n % 9}", sort: "name" },`,
        `            extract: { token${n}: { from: "body", jsonpath: "$.token" } },`,
        `            check: { status: 200 },`,
        `        });`,
        `        vu.log.info(String(r${n}.status), vu.vars.token${n} ?? "");`,
      );
    }
    out.push(`        await vu.sleep({ random: { min: "1s", max: "3s" } });`, `    });`);
  }
  out.push(`});`, ``, `export default defineProject({`, `    name: "Generated",`, `    profiles: { local: { default: true, http: { baseUrl: "http://localhost" } } },`, `    tests: { load: { duration: "1m", flows: [{ flow: recorded, loops: 1 }] } },`, `});`, ``);
  return out.join("\n");
}
