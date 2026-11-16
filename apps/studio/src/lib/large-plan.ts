// A generated plan of a given size, for measuring the studio on large plans (the browser
// preview opens one with `?large=<requests>`).

/** A single-file plan with `requests` requests in transactions of five, each followed by a
 * think time. */
export function largePlan(requests: number): string {
  const out = ["version: 3", "name: Large plan", "tests:", "  load:", "    duration: 1m", "    flows:", "      - flow: main", "        loops: 1", "profiles:", "  default:", "    default: true", "    http:", "      baseUrl: http://localhost:8080", "flows:", "  main:", "    name: Main", "    steps:"];
  for (let t = 0; t * 5 < requests; t++) {
    out.push("      - transaction:", `          name: T${t}`, "          steps:");
    for (let i = t * 5; i < Math.min(requests, t * 5 + 5); i++) {
      out.push("            - request:", `                name: R${i}`, `                path: /api/item/${i}`, `                rec: ${(i * 2654435761 >>> 0).toString(36).slice(-4)}`, "                headers:", "                  accept: application/json", `                  x-index: "${i}"`, "            - think: 1s");
    }
  }
  return out.join("\n") + "\n";
}
