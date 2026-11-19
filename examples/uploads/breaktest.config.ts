import { defineProject, flow } from "breaktest";

export const upload = flow({ name: "Upload" }, async (vu) => {
  await vu.post("/echo", {
    name: "Send file",
    body: {
      multipart: {
        fields: { description: "People for the import" },
        files: [{ name: "file", file: "people.csv", contentType: "text/csv" }],
      },
    },
    check: { jsonpath: "$.parts[1].filename", equals: "people.csv" },
  });
  await vu.post("/echo", {
    name: "Latin form",
    encoding: "ISO-8859-1",
    body: { form: { name: "Fixture Café" } },
    check: { contains: "charset=ISO-8859-1" },
    query: { name: "", name2: "" },
    headers: { "X-Header": "" },
  });
});

export default defineProject({
  name: "Uploads",
  assets: ["people.csv"],
  profiles: { local: { http: { baseUrl: "http://127.0.0.1:8080" } } },
  tests: { once: { duration: "1m", flows: [{ flow: upload, loops: 1 }] } },
});
