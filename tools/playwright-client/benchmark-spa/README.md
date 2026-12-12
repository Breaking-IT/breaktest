# SPA Browser Resource Benchmark

Reproducible persistent-document Single Page Application (SPA) workload for benchmarking headless browser memory retention, CDP overhead, and CPU usage under long-running sessions without main-document navigations.

## Components

- `../spa-site.js`: Standalone Node.js HTTP + SSE test application (`http://127.0.0.1:8081` by default) serving:
  - Persistent SPA shell (`/`), ~11 KB stylesheet (`/static/spa.css`), ~251 KB client bundle (`/static/spa.js`), and cacheable SVG item/avatar assets.
  - Session-authenticated endpoints (`GET /api/session`, `POST /api/login`, `GET /api/me`) preserving per-user `HttpOnly` cookies, cart state, and user notes.
  - Client-side `history.pushState` routing across `/`, `/catalog`, `/item/:id`, and `/account` with delegated event listeners and bounded client state.
  - Repeated `fetch` calls (`/api/items`, `/api/items/:id`, `/api/cart`, `/api/notes`), `XMLHttpRequest` (`/api/xhr-summary`), 2s background polling (`/api/poll`), and Server-Sent Events (`/api/events`).
  - `GET /__stats` returning route counts, estimated request bytes and response payload bytes. The totals exclude the stats endpoint and favicon. SSE bytes include streamed messages.
- `breaktest.config.ts` & `flows/spa-session.ts`: BreakTest flow executing `SPA Login` once per VU (verifying per-user `#user-badge` isolation) followed by repeating `SPA Browse & Filter`, `SPA Item & Cart`, and `SPA Account` transactions inside the persistent main document.

## Running

Start the local SPA server in one terminal:

```sh
node tools/playwright-client/spa-site.js 8081
```

Validate one user iteration against the local server:

```sh
bt validate tools/playwright-client/benchmark-spa --param BASE_URL=http://127.0.0.1:8081
```

Run a sustained load test (50 or 100 concurrent virtual browser users):

```sh
# 50 users (10s ramp + 3m steady state)
bt run tools/playwright-client/benchmark-spa --test load --no-db \
  --param BASE_URL=http://127.0.0.1:8081 \
  --workers 8 --users 50 --ramp-up 10s --duration 190s

# 100 users (20s ramp + 30m sustained retention test)
bt run tools/playwright-client/benchmark-spa --test load --no-db \
  --param BASE_URL=http://127.0.0.1:8081 \
  --workers 8 --users 100 --ramp-up 20s --duration 1820s
```

Restart the site for each pass so counts start at zero. Compare completed iterations and per-route counts with server totals from the same run. Poll counts and SSE bytes vary with elapsed time. Treat partial iterations at shutdown separately. For memory retention, compare equal time windows after ramp-up and report browser and generator memory separately.

```sh
curl -s http://127.0.0.1:8081/__stats
```
