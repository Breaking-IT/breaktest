## Defaults for writing BreakTest scripts
- Prefer one flow per `flows/<id>.ts`. Short, related flows can share a file.
- Keep transactions and groups inline in execution order so readers can follow the flow top to bottom. Use helpers only for shared logic or complex details.
- Await requests directly. Prefer native `check` and `extract` request options and read extracted values from `vu.vars`. Capture a response only when later logic needs it.
- Format profile `variables` with one entry per line and group related settings together.
- In `vu.parallel([...])`, put each simple request on one line.
- Give full or changing URLs a stable path-based `name`. Replace changing parts in the name with literal placeholders like `{hash}`, `{id}` or `{ts}` so equivalent requests aggregate. Keep the actual URL intact.
- Prefer profile Test Data (`files: ["data/users.csv"]`) and read columns via `vu.vars`. Reserve in-script `csv()` for cases needing explicit row selection or timing.
- About to create more than one new flow or test, even just a couple? Put them in a separate folder of their own, named after the work (a benchmark, a feature), from the start: `folder: "Checkout benchmark"` on each test and profile, and the flows in `flows/checkout-benchmark/`. Reuse existing profiles and flows where they fit, and leave them where they are. Names stay unique in the project: `checkout-peak`, not a second `peak`. A single addition goes in the folder of what it belongs to, or in none.
