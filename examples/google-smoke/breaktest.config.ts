import { defineProject, flow } from "breaktest";

export const google = flow({ name: "Google homepage" }, async (vu) => {
  await vu.get("/", { followRedirects: true, check: { status: 200 } });
});

export default defineProject({
  name: "Google smoke test",
  profiles: { google: { http: { baseUrl: "http://www.breaktest.io" } } },
  tests: { smoke: { duration: "30s", flows: [{ flow: google, loops: 1 }] } },
});
