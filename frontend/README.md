# Frontend

The web app of "For legal reasons this is game", a paper-trading exchange: React 19,
TypeScript and Vite, styled with Tailwind CSS 4 and shadcn/ui, with TanStack Query for the
backend's API and TradingView Lightweight Charts for the price chart. How it's designed and
built, page by page, is in [REDESIGN.md](REDESIGN.md).

## Development

```bash
npm install
npm run dev
```

The app runs on http://localhost:5173 and sends `/api` to the backend on localhost:8000
(`vite.config.ts`), so start the backend first (the dev stack in `compose.yaml`).

| Script | What it does |
|---|---|
| `npm run dev` | The app with hot reload |
| `npm run build` | Type-checks and builds into `dist/` |
| `npm run lint` | ESLint, tests included |
| `npm run preview` | Serves `dist/` |
| `npm run test:e2e` | The end-to-end tests (below) |
| `npm run e2e:stack` | Only the tests' backend, to keep it running |

## End-to-end tests

The Playwright tests in `e2e/` click through the app in Chrome against the real backend,
router, trading engines and event consumer: every page, placing orders (a buy that waits in
the book, one that fills, one the money doesn't cover), cancelling them, the order form's
checks, deposits, closing an account, users, the admin forms (editing a market too), phone
layouts, the theme, and what the app says when something is missing or the server can't be
reached.

### What they need

- **Docker**, running. The tests start their own Postgres, TigerBeetle and Redis containers.
  TigerBeetle is pinned to 0.16.67, the release the backend's client was made for, as in the
  backend's own tests.
- **Rust**: the backend (with the event consumer), the router and the trading engine are
  built from this checkout.
- **Node** 22.18 or newer (it runs the test data script, `e2e/seed.ts`, as TypeScript).
- **Google Chrome**. Playwright starts it with a fresh profile, so yours isn't touched.
  Without Chrome, download Playwright's own browser once (about 290 MB) and use it instead:
  `npx playwright install chromium`, then `PW_BROWSER=chromium npm run test:e2e`.
- **Ports 8000, 50052 and 50053 free** (the backend, the consumer and the router). The
  backend can't use another port, so stop the dev stack first (`docker compose down`).

### Run them

```bash
npm run test:e2e
```

This type-checks the tests, then Playwright starts the test stack, builds the app and serves
it on port 4180, runs the tests (several files at once), and stops everything again. The
test stack (`e2e/stack.sh`) builds the Rust code, starts the containers, then the router,
the backend, the event consumer and one trading engine per market (BTC-USD and ETH-USD), and
adds the test data. The first run builds the Rust code, which takes a few minutes; after
that a run takes about 40 seconds. A test that fails runs once more, and the report calls it
"flaky" if it passes then.

### When a test fails

```bash
npx playwright show-report
```

The report has each failed test's screenshot and its trace: every step, with the page as it
was, the network requests and the console. The stack's logs (build, engine, backend) are in
`e2e/.stack/`.

### In CI

`.github/workflows/frontend.yaml` runs on pull requests into `main`, and on pushes to it, that
change `frontend/` or the Rust code the tests run (the backend, router, engine and `proto`).
Once it's on `main`, it can also be started by hand from the Actions tab. Two jobs:

- **lint, types and build**: `npm run lint`, `npm run build` (which type-checks the app
  first) and the tests' type check, `npx tsc -p e2e`.
- **end-to-end tests**: builds the Rust code (cached between runs), then runs
  `npm run test:e2e` in the runner's Google Chrome. There, a `test.only` left in fails the
  run, and GitHub marks each failure at the test's line.

When the end-to-end tests fail, the run's summary page has an `e2e-report` artifact with the
report and the stack's logs. Unzip it and open the report with
`npx playwright show-report <unzipped folder>/playwright-report`.

### While writing tests

Keep the stack running in one terminal, and the tests use it instead of starting their own:

```bash
npm run e2e:stack
```

Then, in another terminal, run one file, watch it in a window, or step through it:

```bash
npx playwright test e2e/trade.spec.ts --headed
```

```bash
npx playwright test --ui
```

The stack's data keeps what earlier runs added (users, orders, ledgers, trades), so a test
mustn't count on being the first: a fill in one test moves the last price for the others.
Ctrl+C stops the stack and removes its containers.

### The test data

`e2e/seed.ts` adds, through the API: the BTC-USD and ETH-USD markets, the users alice, bob
and carol, their accounts and deposits, and alice's orders in every state. The engine and the
consumer do the rest: three of bob's sells fill part of her buy at 63,500.00, she cancels
another, and sells at 66,000.00 (hers) and 67,000.00 (bob's) wait in the book. The engine
can't trade in the past, so two days of BTC-USD history go straight into Postgres. What it
made is in `e2e/.stack/seed.json`.

Two things the tests rely on: what the engine does with an order reaches the backend a moment
after the request (the app follows the order for a few seconds, see
`src/features/order/follow-order.ts`), and the engine charges no fees until after the
evaluation (`tradingengine/src/events.rs`).

### How the tests are written

- `e2e/fixtures.ts` gives each test what it asks for: `trader`, a new user of its own with
  1 BTC and 10,000 USD, so its orders and balances don't mix with another test's; `actAs`,
  which makes the app act as a user; and `seed`, the test data's IDs.
- Elements are found the way people see them: by role and name (`getByRole("button", { name:
  "Place buy order" })`), not by CSS classes, so a redesign doesn't break the tests but a
  missing label does.
- `expect(...)` waits until it's true, so there are no fixed waits.
