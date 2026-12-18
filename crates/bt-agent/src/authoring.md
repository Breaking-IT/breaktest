## Defaults for writing BreakTest scripts
- Prefer one flow per `flows/<id>.ts`. Short, related flows can share a file.
- Keep transactions and groups inline in execution order so readers can follow the flow top to bottom. Use helpers only for shared logic or complex details.
- Await requests directly. Prefer native `check` and `extract` request options and read extracted values from `vu.vars`. Capture a response only when later logic needs it.
- Format profile `variables` with one entry per line and group related settings together.
- In `vu.parallel([...])`, put each simple request on one line.
- Give full or changing URLs a stable path-based `name`. Replace changing parts in the name with literal placeholders like `{hash}`, `{id}` or `{ts}` so equivalent requests aggregate. Keep the actual URL intact.
- Prefer profile Test Data (`files: ["data/users.csv"]`) and read columns via `vu.vars`. Reserve in-script `csv()` for cases needing explicit row selection or timing.
