# Shop project

`breaktest.config.ts` is the TypeScript entry point. It imports browsing, checkout, a shared
homepage transaction and a generator for fictional account references. The CSV source retains native allocation and
EOF behavior; request checks and extraction run in Rust. Requests that only need native
checks do not read a response in JavaScript.

```sh
cargo run -p bt-engine --example shop_server
```

In another terminal:

```sh
bt check examples/shop --typecheck
bt validate examples/shop --test smoke
```

To edit it in Studio, start the desktop app (`cd apps/studio && pnpm install && pnpm tauri dev`) and open `examples/shop`.

The smoke test runs each flow once against the local mock. Set the acceptance profile
URL to a service you own before running the load test. It uses a closed browsing workload
and an open checkout workload.

The uniform browse delay spans 1–3 seconds and uses the native per-user seeded stream
through `vu.sleep({ random: { min: "1s", max: "3s" } })`. The account reference helper
(`typescript/iban.ts`) uses the fictional `ZZ` prefix and fictional issuers. It uses JavaScript
`Math.random()`, which is not seeded. Missing extraction
values and native checks follow the flow's error policy; checkout uses `onError: "continue"`.
