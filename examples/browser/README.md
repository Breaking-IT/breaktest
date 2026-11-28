# Browser

A flow that drives a real browser with Playwright: `await vu.page()` is the user's own
page, and three transactions time the steps. Each request the browser sends is a request
sample in the transaction it ran in. `bt check` needs no browser; a run does.

```sh
bt check examples/browser
```

To run it, install the browser once (`bt browser install`, which needs Node) and point
`BASE_URL` at a shop whose pages have the headings, buttons and links the flow looks for:

```sh
bt browser install
bt validate examples/browser --param BASE_URL=http://localhost:3000
bt run examples/browser --test smoke --param BASE_URL=http://localhost:3000
```

`--headed` shows the browser's window; `--browser-endpoint ws://…` uses a browser server
elsewhere instead (the [guide](../../docs/TYPESCRIPT.md#browser-flows) shows how).
