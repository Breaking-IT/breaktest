import { indexSource, search, type Query } from "./project-search.ts";
let files = new Map<string, ReturnType<typeof indexSource>>();
self.onmessage = ({
  data,
}: {
  data: {
    id: number;
    sources?: Record<string, string>;
    query: Query;
    dataFiles: boolean;
  };
}) => {
  try {
    if (data.sources) {
      const next = new Map<string, ReturnType<typeof indexSource>>();
      for (const [file, text] of Object.entries(data.sources)) {
        const cached = files.get(file);
        next.set(
          file,
          cached?.text === text ? cached : indexSource(text, file),
        );
      }
      files = next;
    }
    const matches = [...files.values()]
      .filter((f) => data.dataFiles || !f.file || /\.ts$/.test(f.file))
      .flatMap((index) => search(index, data.query));
    self.postMessage({ id: data.id, matches });
  } catch (error) {
    self.postMessage({ id: data.id, error: String(error) });
  }
};
