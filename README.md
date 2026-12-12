*This project has been created as part of the 42 curriculum by mchoma, alvcampo, jel-ghna, megardes.*

# For Legal Reasons, this is Game

## Description

**For Legal Reasons, this is Game** is a multiplayer trading game played in the browser. Every player gets play money and trades stocks and coins (Apple, Nvidia, Bitcoin, ...) against the other players on a real exchange: a central limit order book with a matching engine we wrote ourselves. Prices are not fed from outside. They move only because players buy and sell, so the market is the game board and the other players are the opponents.

The goal of the project was to build the kind of system a real exchange runs on, and to make it fun: an order book that matches in microseconds, money that can never be created or lost by a bug, live updates for everyone watching a market, and a game layer (quests, daily rewards, a rich list) on top.

### Key features

- **A real exchange.** Limit orders that stay in the book until they fill or you cancel them (good‑till‑cancelled), price‑time priority, partial fills and self‑trade prevention.
- **Play money that adds up.** Every balance and every movement of money lives in TigerBeetle, a double‑entry financial database. An order first reserves its funds in a hold account, so a player can never spend money twice.
- **Live markets.** Each market page receives every new trade over a WebSocket, with a price chart, the order book, the trade tape and your own orders.
- **Many players, one book.** Any number of players on different computers trade on the same book at the same time.
- **Gamification.** A 500 EUR welcome bonus, a 7‑day daily reward streak, 25 quests handed out every 5 minutes, and a leaderboard ("Rich list") of everyone's net worth.
- **Roles.** Visitors, players, the house and admins see different pages and may call different endpoints. Admins open markets, add assets, set daily rewards and fund players.
- **Login with Keycloak** (OpenID Connect / OAuth 2.0, authorization code flow with PKCE). Tokens stay on the server; the browser only holds an `HttpOnly` session cookie.
- **Runs on Kubernetes**, with one trading‑engine pod per market started on demand by KEDA, and secrets served by Infisical.

---

## Instructions

### Prerequisites

| Tool | Why | Tested with |
|---|---|---|
| Docker | builds the images and runs minikube | 27+ |
| minikube | the local Kubernetes cluster | 1.36+ |
| kubectl | applies the manifests | 1.33+ |
| make, bash, curl, jq, openssl | the setup scripts | any recent |
| python3 | `seed.sh` and `demo.sh` | 3.10+ |

The machine needs about **6 CPUs and 10 GB of RAM** free for the cluster (`start.sh` asks minikube for exactly that), and internet access the first time to pull images and the KEDA manifest.

Nix is only needed if you want to build the Rust services outside Docker (`make compile_all`).

### Configuration

All configuration is in a single `.env` file at the root of the repository. `make` copies `.env.example` to `.env` if you have none. The example values are throwaway development secrets and are fine for an evaluation; for anything else, generate your own (the comments in `.env.example` say how).

`.env` is ignored by git. On `make`, the secrets listed in `INFISICAL_APP_SECRETS` are pushed into Infisical, and the Infisical operator writes them into the Kubernetes Secret the services read. The services never read `.env` themselves.

The passwords you log in with are also in `.env`:

| Account | Password variable | What it is |
|---|---|---|
| `e2e-admin` | `E2E_ADMIN_PASSWORD` | the house (admin) |
| `e2e-user` | `E2E_USER_PASSWORD` | a plain player |
| `whale`, `ace`, `maverick`, `rookie` | `PLAYER_PASSWORD` | players made by `make demo` |

New players can also register from the login page.

### Running it

```bash
make            # start minikube, build every image, deploy the whole stack, seed the markets
```

The first run takes several minutes (Keycloak builds itself on first start). Then:

1. Trust the local certificate authority that `make` writes to `~/transcendence-notes/local-ca.crt` in your browser (or accept the warning).
2. Open **https://localhost:8443**. Keycloak is at https://keycloak.localhost:8443.
3. Log in, open a market, and trade.

Other targets:

| Command | What it does |
|---|---|
| `make demo` | creates four players and has them trade on every market for 60 rounds (`./demo.sh --live` keeps going) |
| `make seed` | (re)creates the markets, prices and house orders from `seed/prices.json` |
| `make redeploy` | rebuilds the images and restarts the services after a code change |
| `make logs` / `make ps` | follow the logs / list the pods |
| `make down` | stops the cluster and keeps all data |
| `make clean` | deletes the cluster and **all** its data (asks first) |
| `make reset` | `clean`, then `up` |

### Running the tests

```bash
cd tradingengine && cargo test          # matching engine tests
cd backend && cargo test --lib --bins   # backend unit tests, nothing else needed
```

The tests in `backend/tests` need a real Postgres, Redis and TigerBeetle, and `integration_test` and `auth_routes_test` also a running backend. The engine's Redis tests are `#[ignore]`d and need `REDIS_URL`. `.github/workflows` shows how each group is set up.

CI builds, lints with clippy, runs the unit and integration tests, and deploys the router, KEDA, the engine and the backend into a `kind` cluster to run the end‑to‑end tests there. `leaderboard_test` and `live_trades_test` are not part of CI.

---

## Team Information

| Login | Name | Role(s) | Responsibilities |
|---|---|---|---|
| **mchoma** | Michal Choma | Product Owner, Technical Lead / Architect, Developer | Product vision and priorities; architecture of the services and the Kubernetes deployment; TigerBeetle cluster; router service |
| **alvcampo** | Alvaro Campos | Project Manager / Scrum Master, Developer | Weekly meetings, tickets and their conventions, tracking progress; backend API, settlement consumer, authentication, frontend |
| **jel-ghna** | Yousef Elghanam | Developer | Frontend and design; trading engine |
| **megardes** | Mehras Meydani | Developer | Trading engine (order book and matching) |

---

## Project Management

- **Organisation.** The project was split by service (engine, backend API, consumer, frontend, infrastructure), each with an owner, connected by contracts written first as Protobuf files in `proto/`. Work was cut into small tickets and delivered through pull requests, with review by another member before merging.
- **Meetings.** One meeting a week to plan and review the tickets, plus quick syncs on Discord when something blocked.
- **Tools.** GitHub Issues and pull requests for tickets and reviews (naming convention in `docs/TICKETING.md`), Trello for day‑to‑day tracking, GitHub Actions for CI and SonarQube for code analysis.
- **Communication.** Discord.

---

## Technical Stack

### Frontend
- **React 19 + TypeScript**, built with **Vite**.
- **Tailwind CSS 4** for utilities, on top of our own design tokens (see *Design system* below).
- **TanStack Query** for server state, caching and refetching.
- **lightweight‑charts** for the candlestick price chart.
- Types for the API payloads are generated from the Rust structs with **ts‑rs** (`cargo test export_bindings` in `backend/`) and copied into `frontend/src/types`.
- Served by **nginx**, which also proxies `/api` (including WebSockets) to the backend.

### Backend (all Rust)
- **API**: **Axum 0.8** on Tokio, **SQLx** for Postgres (queries and migrations), **tower‑sessions** with a Redis store, **openidconnect** for the Keycloak login.
- **Router**: a **tonic** gRPC server that receives the engine commands and queues them in Redis per market.
- **Trading engine**: our own matching engine (`tradingengine/`), one process per market, state saved in Redis after every command.
- **Settlement consumer**: a gRPC server that receives the engines' event streams and settles them in TigerBeetle and Postgres.

### Databases
- **PostgreSQL**: users, assets, markets, orders, trades, rewards. Chosen for relations, constraints and `LISTEN/NOTIFY`, which drives the live trade feed.
- **TigerBeetle**: every balance and every transfer. Chosen because it is built for exactly this: double‑entry, strict serializability, two‑phase (pending) transfers, rules such as "debits must not exceed credits" enforced by the database itself, and a 3‑replica cluster so a node can fail without losing money. See the TigerBeetle module below.
- **Redis**: login sessions (backend), and the command queues and saved engine state (engine).

### Infrastructure
- **Kubernetes** (minikube locally, kind in CI), **KEDA** for scaling the engines, **ingress‑nginx** for HTTPS, **Keycloak** for identity, **Infisical** and its Kubernetes operator for secrets.

### Why these choices
- **Rust everywhere on the server**: the engine and the money paths need predictable latency and no data races, and sharing one language lets the backend, consumer and engine share the Protobuf types (`proto/`).
- **A separate engine per market**: matching has to be single‑threaded per book to be deterministic, but different markets are independent. One small process per market gives both.
- **Two databases**: Postgres is good at describing things (who, what, which order); TigerBeetle is good at counting money. Each holds what it is good at, and every id is shared so they can be reconciled.

---

## Architecture

```
 Browser ──HTTPS──► ingress-nginx ──► frontend (nginx, React build)
                                  └─► /api ──► backend (Axum)
                                                │  ├─ Postgres  (orders, markets, users…)
                                                │  ├─ TigerBeetle (balances, holds, transfers)
                                                │  ├─ Redis     (sessions)
                                                │  └─ Keycloak  (login, roles)
                                                │
                                                └─gRPC─► router ──RPUSH──► Redis  task:pending:<market>
                                                                            │     task:to_be_created ◄── KEDA watches
                                                                            ▼
                                                    tradingengine pod (one per market, 0–8 pods)
                                                                            │ gRPC stream (events)
                                                                            ▼
                                                    consumer ──► TigerBeetle (settle trades, refunds)
                                                             └─► Postgres (order status, trades, NOTIFY)
                                                                            │
                                    backend LISTEN ◄────────────────────────┘ ──WebSocket──► browsers
```

The life of an order:

1. The browser posts the order with an idempotency key (`POST /api/v1/users/{id}/orders`). The backend validates it against the market's rules and saves it with an outbox row in one transaction.
2. The backend creates a **hold account** in TigerBeetle for the order and moves the maximum the order could spend into it. If the player can't afford it, TigerBeetle refuses and the order is rejected.
3. The backend sends the order over gRPC to the **router**, which pushes it onto the market's Redis queue and answers "queued" at once. If no engine is running for that market, it also pushes the market onto `task:to_be_created`.
4. **KEDA** sees that list and starts a `tradingengine` pod. The pod atomically claims the market, loads its saved book from Redis, and starts popping commands. Each engine serves its market for a short turn and then exits, so engines are recycled; its state is saved after every command, so nothing is lost between turns.
5. The engine matches the order and streams execution reports and trade settlements to the **consumer**.
6. The consumer batches events in a three‑stage pipeline (prepare → ledger → commit): it moves the money in TigerBeetle with linked transfers (trade legs, release of unused holds), then records orders and trades in Postgres and calls `pg_notify`.
7. Every backend pod is `LISTEN`ing; it pushes the trade to every WebSocket open on that market.

All transfer ids are derived from the trade or order, so replaying any step is safe: TigerBeetle answers `Exists` and nothing moves twice.

---

## Database Schema

### PostgreSQL (`backend/migrations/`)

```
users ─┬─< accounts >── ledgers ──< markets (base_ledger, quote_ledger, fee_account)
       │                               │
       ├─< orders >────────────────────┘
       │     │  (base_account_id, quote_account_id → accounts)
       │     └─< trades (buyer_order_id, seller_order_id)
       ├─< daily_claims >── daily_rewards (day 1–7)
       └─< quests
outboxes: tb_outbox (accounts), order_outbox (orders), market_outbox (markets)
```

| Table | Key fields | Notes |
|---|---|---|
| `users` | `user_id UUID PK`, `user_name TEXT`, `keycloak_sub TEXT UNIQUE`, `is_house BOOL`, `is_system BOOL` | created on first login from the Keycloak `sub` |
| `ledgers` | `ledger_id INT PK` (= TigerBeetle ledger), `symbol TEXT UNIQUE`, `name`, `decimals SMALLINT 0–18`, `enabled BOOL` | one per asset (EUR, AAPL, BTC…); disabled, never deleted |
| `accounts` | `account_id UUID PK` (= TigerBeetle id), `account_ledger_id FK`, `account_user_id FK`, `account_code_type` (user / fee / source), `account_status` (`processing`/`active`) | a player's wallet for one asset; balances are **not** stored here |
| `markets` | `market_id INT PK`, `symbol UNIQUE`, `base_ledger_id FK`, `quote_ledger_id FK`, `fee_account_id FK`, `status` (`trading`/`cancel_only`/`halted`), min quantities, steps, `maker_fee_bps`, `taker_fee_bps` | e.g. `AAPL/EUR` |
| `orders` | `order_id UUID PK`, `idempotency_key UNIQUE`, `command_id UNIQUE`, `user_id FK`, `market_id FK`, `side`, `order_type`, `time_in_force`, `base_quantity`/`quote_quantity` (exactly one), `limit_price`, `trigger_price`, `expire_time`, `reserved_amount`, `submission`, `status`, `filled_base_quantity`, `filled_quote_quantity` | amounts are `NUMERIC(39,0)` to hold any `u128` |
| `trades` | `trade_id UUID PK`, `market_id FK`, `buyer_order_id FK`, `seller_order_id FK`, `price`, `base_quantity`, `quote_quantity`, `buyer_fee`, `seller_fee`, `taker_side`, `engine_time` | written only by the consumer |
| `daily_rewards` | `day 1–7 PK`, `ledger_id FK`, `amount` | set by admins |
| `daily_claims` | `(user_id, claim_date) PK`, `streak_day`, `transfer_id UNIQUE` | the unique transfer id makes a retried claim pay once |
| `quests` | `quest_id PK`, `user_id FK`, `quest_key`, `reward_eur`, `assigned_at`, `completed_at`, `transfer_id UNIQUE`, `paid_at` | |
| `*_outbox` | `id`, aggregate id, `created_at`, `processed_at`, and `last_attempt_at` for orders and markets | transactional outbox: background loops retry until TigerBeetle / the engine has it |

### TigerBeetle

| Account code | Flags | Role |
|---|---|---|
| 1 User | debits must not exceed credits | a player's wallet (same id as `accounts.account_id`) |
| 2 Fee | debits must not exceed credits | for a market's fees (none are charged yet, see *Known limitations*) |
| 3 Source | none | the house's source of play money (welcome bonus, rewards, deposits) |
| 4 Hold | debits must not exceed credits | one per order (id = order id), holds what the order may spend |

Transfer codes: Trade, FeeCollection, ProvisioningFromSource, Hold, CloseAccount, Refund, Reward. The `user_data_128` field carries the owning user's id, so balances can be grouped per player.

---

## Features List

| Feature | Description | Worked on by |
|---|---|---|
| Matching engine | Order book with price‑time priority, GTC limit orders, partial fills, self‑trade prevention, cancel, state saved in Redis | megardes, jel-ghna, alvcampo, mchoma |
| Router + on‑demand engines | gRPC → Redis queue per market; KEDA starts an engine pod per market | mchoma, alvcampo |
| Settlement consumer | Batched, idempotent settlement of engine events in TigerBeetle and Postgres | alvcampo |
| Public REST API | `/api/v1`: users, accounts, ledgers, markets, orders, trades, book, ticker, rewards, quests, leaderboard | alvcampo, jel-ghna, mchoma |
| Live trades | WebSocket per market fed by Postgres `LISTEN/NOTIFY`, with resync and reconnect | alvcampo |
| Login and sessions | Keycloak OIDC with PKCE, server‑side tokens, Redis sessions, CSRF `Origin` check, custom login theme | alvcampo |
| Roles and permissions | Visitor / player / house / admin, enforced in every handler and in the UI | alvcampo |
| Market page | Candlestick chart, order book, trade tape, order ticket, your orders | jel-ghna, alvcampo |
| Wallet | Open and close wallets per asset, balances, transfer history | jel-ghna, alvcampo |
| Admin desk | Add assets, open/halt markets, set daily rewards, fund players | jel-ghna, alvcampo |
| Gamification | Welcome bonus, daily streak, quests, leaderboard, payout animations | alvcampo, jel-ghna |
| Design system | Tokens, fonts, icons and reusable UI components | jel-ghna, alvcampo |
| Privacy Policy and Terms of Service | Linked in every page's footer | jel-ghna, alvcampo |
| Kubernetes deployment | Manifests, KEDA, ingress with TLS, single‑command `make` | mchoma, alvcampo |
| Secrets | Infisical server + operator; nothing secret in the repository | mchoma, alvcampo |
| Seed and demo | Markets from real prices, house liquidity, bot players | alvcampo |
| CI | Build, clippy, unit, integration and Kubernetes end‑to‑end tests | alvcampo, jel-ghna, megardes, mchoma |

---

## Modules

### Points

| # | Module | Type | Points |
|---|---|---|---|
| 1 | Web: use a framework for both frontend and backend | Major | 2 |
| 2 | Web: real‑time features (WebSockets) | Major | 2 |
| 3 | User management: advanced permissions system | Major | 2 |
| 4 | Gaming: remote players | Major | 2 |
| 5 | Gaming: multiplayer game (more than two players) | Major | 2 |
| 6 | DevOps: backend as microservices | Major | 2 |
| 7 | **Module of choice: Kubernetes orchestration with on‑demand engines** | Major | 2 |
| 8 | Web: custom design system | Minor | 1 |
| 9 | Accessibility: support for additional browsers | Minor | 1 |
| 10 | User management: remote authentication with OAuth 2.0 | Minor | 1 |
| 11 | Gaming: gamification system | Minor | 1 |
| 12 | **Module of choice: TigerBeetle, a transactional, replicated ledger** | Minor | 1 |
| | **Total** | 7 Major + 5 Minor | **19** |

14 points are required; the remaining 5 are bonus.

### 1. Framework for frontend and backend (Major)
- **Frontend: React** (`frontend/src`), with hooks, TanStack Query and Vite.
- **Backend: Axum** (`backend/src/main.rs`): routing, extractors (`AuthUser`, `AdminUser`), middleware (`require_origin`, session layer) and shared state.
- *Why:* React has the ecosystem we needed (charts, query caching). Axum is the most used Rust web framework, built on Tokio and Tower, which the rest of our Rust services also use.
- *Who:* jel-ghna, alvcampo.

### 2. Real‑time features (Major)
- `backend/src/live_trades.rs`: `GET /api/v1/markets/{symbol}/ws` opens a WebSocket. One Postgres `LISTEN` per backend pod feeds a Tokio broadcast hub, so a trade written by the consumer reaches every browser on that market on every pod.
- **Graceful connection handling:** ping every 30 s; a client that is too slow is closed instead of slowing the others; if the Postgres listener drops or goes silent (heartbeat every 30 s), it reconnects with backoff and sends `resync` so clients reload what they missed.
- **Client:** `frontend/src/lib/liveTrades.ts` reconnects with exponential backoff (up to 15 s), refetches on reconnect, and merges REST history with live trades without duplicates.
- *Who:* alvcampo.

### 3. Advanced permissions system (Major)
- **Roles** come from Keycloak realm roles (`backend/src/auth/policy.rs`): `admin` (the house's staff), `house` (house accounts, left out of the leaderboard), and every other logged‑in `user`. Visitors who are not logged in are guests.
- **Enforcement** in every handler: `AdminUser` extractor (403 for non‑admins), `check_user_path` (403 on someone else's user id), `check_owner` (404 on someone else's account or order, so its existence isn't leaked). Admins may *read* any player's data but never *write* on their behalf. All rules are unit‑tested in `policy.rs` and end to end in `backend/tests/auth_routes_test.rs`.
- **Different views per role** (`frontend/src/App.tsx`): guests can browse markets, the book and trades; players get wallet, orders, rewards and the rich list; admins get the *Admin* desk to list and fund players, add assets, open/halt markets and set the daily rewards.
- **User and role management (CRUD) in the identity provider, by design:** users are created (self‑registration or by an admin), viewed, edited, disabled, deleted and given roles in Keycloak's admin console, which is the single source of truth for identity. We chose this so that no credential or role ever lives in our own database: the app cannot be tricked into granting a role, and a role change or a disabled account takes effect everywhere at the next token refresh (the backend refreshes and re‑reads roles automatically, and ends the session if Keycloak refuses). Inside the app, admins list and search every player, view their data read‑only and fund their wallets from the Admin desk.
- *Who:* alvcampo.

### 4. Remote players (Major)
- Players on different computers trade on the same order book in real time; each sees the others' trades live (module 2) and the book updates within seconds.
- **Latency and retries:** every order and deposit carries an idempotency key generated in the browser (`uuidv7`), so a retried request after a timeout can never create a second order. Every step after that (outboxes, TigerBeetle ids derived from the order, engine command cache) is idempotent too.
- **Disconnections and reconnection:** sessions are server‑side, so a dropped connection doesn't log the player out; the WebSocket reconnects by itself and resyncs; orders keep working in the engine while the player is away and their result is there when they return.
- *Who:* alvcampo, megardes, jel-ghna.

### 5. Multiplayer game, more than two players (Major)
- Each market is one shared game where any number of players compete at once. `make demo` shows four bots plus you trading on every market at the same time.
- **Fair mechanics:** strict price‑time priority in the engine (`tradingengine/src/book.rs`), the same rules for everyone, self‑trade prevention, and funds reserved before an order reaches the book, so nobody can trade with money they don't have.
- **Synchronisation:** one engine per market processes commands strictly in order, and every client is updated from the same event stream.
- *Who:* megardes, jel-ghna, alvcampo, mchoma.

### 6. Backend as microservices (Major)
Five services, each with one job, talking only through defined interfaces (`proto/*.proto`):

| Service | Responsibility | Interface |
|---|---|---|
| `backend` | public REST/WebSocket API, auth, validation, holds | HTTP; gRPC client of the router |
| `router` | accept engine commands and queue them per market | gRPC `TradingEngine` service → Redis lists |
| `tradingengine` | match one market's orders | pops its Redis queue; gRPC stream to the consumer |
| `consumer` | settle engine events | gRPC `EventConsumer.PublishEvents` |
| `frontend` | serve the web app | HTTP |

They share no memory and can be scaled separately (engines 0–8 by KEDA; one backend pod; one consumer, guarded by a Postgres advisory lock).
- *Who:* mchoma, alvcampo, megardes.

### 7. Module of choice (Major): Kubernetes orchestration with on‑demand engines

**What it is.** The whole stack runs on Kubernetes and comes up with one command (`make`). It is not just "containers on Kubernetes": the cluster is part of the design.
- Manifests for every service, database and dependency (`k8s/`, `*/k8s/`, `tigerbeetle/`, `keycloak/`, `infisical/`). The application runs in the `transcendence` namespace; TigerBeetle, Keycloak and Infisical have their own.
- **KEDA** scales the trading engine from 0 to 8 pods on the length of the Redis list `task:to_be_created` (`tradingengine/k8s/scaledobject.yaml`). A market with no engine asks for one; a pod starts, atomically claims the market (`BLPOP`), restores its book from Redis and serves it for a turn, then hands it back. `start.sh` caps the kubelet's crash‑loop back‑off at 1 s so recycled engines restart immediately.
- **TigerBeetle as a 3‑replica StatefulSet** with persistent volumes and an init container that formats each replica.
- **Ingress‑nginx with TLS** for the site and Keycloak, a generated CA, CoreDNS rewrite for `keycloak.localhost` inside the cluster.
- **Infisical operator** syncing secrets into a Kubernetes Secret.
- A gRPC health readiness probe and resource requests/limits on the engine pods.
- CI deploys the stack into a `kind` cluster and runs the integration tests there (`.github/workflows/k8s_integration.yaml`).

**Why we chose it.** An exchange has very uneven load: some markets are busy and some are idle. We wanted each market to have its own engine without paying for idle ones, and the platform to survive a pod dying.

**Technical challenges.** Giving each pod exactly one market with no two pods on the same one (atomic claim), saving and restoring an engine's full book and command cache so a restart is invisible, scaling to zero and back, stateful databases (TigerBeetle cluster formatting, Postgres volumes), TLS and DNS inside and outside the cluster, and bootstrapping secrets before the services that need them.

**Value.** Per‑market engines started on demand and gone when idle, pods that Kubernetes restarts, and the same one‑command deployment locally and in CI.

**Why Major.** It covers a whole deployment platform (orchestration, autoscaling on a custom metric with KEDA, stateful sets, ingress/TLS, secret operator) and shaped the architecture of the engine itself. It is comparable in size to the "Backend as microservices" or "Monitoring" DevOps majors.

*Who:* mchoma, alvcampo.

### 8. Custom design system (Minor)
- **Tokens** in `frontend/src/index.css`: a full colour palette in two "materials" (paper and LED board) with semantic variables (`--bg`, `--fg`, `--up`, `--down`…) that swap inside a `.board`, radii, and Tailwind theme mapping.
- **Typography:** Unbounded (display), Schibsted Grotesk (body), Martian Mono (numbers), self‑hosted. The Keycloak login pages use the same theme (`keycloak/theme/flr`).
- **Icons:** `ui/Icon.tsx`.
- **Reusable components** in `frontend/src/ui/`: `Button`, `Chip`, `Field`, `Icon`, `Input`, `Lights`, `Message`, `Panel`, `PanelHead`, `Select` (10), used across every page, plus shared composites in `components/` (`Chips`, `Note`, `Party`, `Reels`…).
- *Who:* jel-ghna, alvcampo.

### 9. Support for additional browsers (Minor)
- Supported: **Google Chrome**, **Mozilla Firefox**, **Safari** and **Microsoft Edge** (latest stable versions), with the same UI and features in each.
- The app only relies on web standards every current browser implements: WebSocket, `fetch`, CSS custom properties, `@layer`, variable web fonts (self‑hosted WOFF2, so no font differs between browsers), hash routing (no server rewrites needed).
- Vendor prefixes for the effects that need them (`-webkit-mask-image`, `-webkit-box-decoration-break`, scrollbar styling) in `index.css`.
- **Known browser‑specific limitations:** the custom thin scrollbar is drawn with `::-webkit-scrollbar`, so Firefox shows its own default scrollbar there; scrolling itself is identical. The decorative corner mask on paper panels uses `-webkit-mask-image`, supported by all four browsers.
- *Who:* jel-ghna, alvcampo.

### 10. Remote authentication with OAuth 2.0 (Minor)
- Login is delegated to **Keycloak** using **OpenID Connect**, the identity layer on top of OAuth 2.0: authorization code flow with **PKCE**, `state` and `nonce` checks, ID token signature verification, refresh tokens, and logout that also ends the Keycloak session from the server (`backend/src/auth/oidc.rs`, `handlers.rs`).
- The backend is a confidential OAuth client (`trading-app`); tokens never reach the browser.
- *Who:* alvcampo.

### 11. Gamification system (Minor)
Four of the listed mechanics, all stored in Postgres and paid through TigerBeetle:
- **Rewards:** 500 EUR welcome bonus on a player's first EUR wallet (`welcome_bonus.rs`).
- **Daily challenge / rewards:** a 7‑day streak, one claim per UTC day, amounts set by admins (`daily.rs`, tables `daily_rewards`, `daily_claims`).
- **Quests (achievements):** 25 quests (`quest_rules.rs`), a new one every 5 minutes, chosen from what the player can actually do; completed automatically from their real orders and paid on claim (`quests.rs`).
- **Leaderboard:** the "Rich list", every player ranked by net worth in EUR (`leaderboard.rs`).
- **Visual feedback:** payout animations and toasts (`Payout.tsx`, `QuestParty.tsx`, `NewQuest.tsx`), a badge on the Rewards link, streak and quest progress on the Rewards page.
- *Who:* alvcampo, jel-ghna.

### 12. Module of choice (Minor): TigerBeetle, a transactional, replicated ledger

**What it is.** All money in the game is held in **TigerBeetle**, a database designed for financial transactions, run as a **3‑replica cluster** (`tigerbeetle/statefullset.yaml`). Postgres knows *what* exists; TigerBeetle knows *how much*.
- Double‑entry accounts per player and asset, with `debits_must_not_exceed_credits`: an overdraft is impossible, the database refuses it.
- **Reservations:** an order moves its maximum cost into its own hold account before it reaches the engine; settlement pays from it and refunds the rest.
- **Two‑phase transfers:** closing a wallet is a pending transfer that closes the account, and reopening it voids that transfer.
- **Linked transfers:** a trade's legs commit together or not at all (`backend/src/consumer/ledger.rs`).
- **Idempotency by design:** every transfer id is derived from the trade, order, claim or user, so retries and replays return `Exists` instead of paying twice.
- Outbox tables in Postgres plus relay loops keep the two databases in step even if one is briefly down.

**Why we chose it.** In a trading game, a bug that creates or loses money breaks the game. We wanted the guarantees to come from the database, not from careful code.

**Technical challenges.** Keeping Postgres and TigerBeetle consistent without distributed transactions (outbox + idempotent ids), batching the consumer's transfers within TigerBeetle's request size without splitting a linked chain, and running the cluster on Kubernetes.

**Value.** Balances that always add up, safe retries everywhere, and a ledger that survives the loss of a replica.

**Why Minor.** It is one, well‑scoped component (the money store), though it shapes the backend and consumer around it.

*Who:* mchoma, alvcampo.

---

## Individual Contributions

> Drawn from the git history. **Each member should complete their own entry with challenges they met.**

**mchoma (Michal Choma)**
- Kubernetes manifests for Postgres, Redis and the backend; backend HPA; TigerBeetle StatefulSet; first version of the router; secret management setup.
- Challenges: My main challenge was going from low-level C, where we can see how every bit works, to high-level abstractions. It took time to get used to accepting promises I couldn't fully understand, and to trust a new abstraction that I can rely on. It is also really demotivating when you spend more than two months learning a technology and the pull request ends up being four files with around 200 lines of configuration. But those 200 lines gave the project as much structure as all of the Rust code written.

**alvcampo (Alvaro Campos)**
- Backend API, order lifecycle and holds, settlement consumer, Keycloak login and permissions, live trades, gamification backend, Protobuf contracts, Infisical integration, `make`/seed/demo scripts, CI, and frontend work with jel-ghna.
- Challenges: 
  Organizing a big project is hard; making things work that are so separate takes time and perspective on all pieces, so I had to dig on    all parts of the project; creating the gRPC contract was specially difficult. 

**jel-ghna (Yousef Elghanam)**
- Frontend: pages, components, design system; work on the trading engine, backend and CI.
- Challenges: 
  Scaling the trading engine service to contain more than one market, each handled in a separate thread is a challenge I still haven't tackled yet, because we need to evaluate the project soon; Adapting to the team needs from me, by switching from working on the frontend to the backend (including reading, reviewing, understanding and improving/upgrading a codebase that was new to me) and dropping the implementation of a multithreaded trading engine was the challenge that I did not know I could handle as well as I did.

**megardes (Mehras Meydani)**
- Trading engine: order book, matching, order types, tests.
- Challenges: understanding the rules of regular trading engines and implementing them in a new language and still making sure that the code is efficient enough was the hardest part. as well as going from a language like c to rust was also one of the harder issue I had to deal with as it took me a while to stop thinking about each algorithm at such a low level and to get used to using rust safety correctly.

---

## Known limitations

- **Only GTC limit orders work.** The REST API also accepts market, stop and GTD/IOC/FOK orders, but the engine rejects them. Use the web app, which only offers limit orders.
- **No modify.** An order can be cancelled, not changed.
- **No fees are charged.** Markets carry maker and taker rates and a buy reserves room for them, but the engine reports every fee as 0. The reserve is returned when the order ends.

---

## Resources

- [ft_transcendence subject](https://projects.intra.42.fr/) (42)
- [Axum documentation](https://docs.rs/axum) · [Tokio tutorial](https://tokio.rs/tokio/tutorial) · [tonic](https://github.com/hyperium/tonic) · [SQLx](https://github.com/launchbadge/sqlx)
- [TigerBeetle documentation](https://docs.tigerbeetle.com/) · [Two‑phase transfers](https://docs.tigerbeetle.com/coding/two-phase-transfers/)
- [Keycloak documentation](https://www.keycloak.org/documentation) · [RFC 6749 OAuth 2.0](https://www.rfc-editor.org/rfc/rfc6749) · [RFC 7636 PKCE](https://www.rfc-editor.org/rfc/rfc7636) · [OpenID Connect Core](https://openid.net/specs/openid-connect-core-1_0.html)
- [Kubernetes documentation](https://kubernetes.io/docs/) · [KEDA Redis Lists scaler](https://keda.sh/docs/latest/scalers/redis-lists/) · [Infisical Kubernetes operator](https://infisical.com/docs/integrations/platforms/kubernetes/overview)
- [React](https://react.dev/) · [TanStack Query](https://tanstack.com/query) · [Tailwind CSS](https://tailwindcss.com/docs) · [lightweight‑charts](https://tradingview.github.io/lightweight-charts/)
- FIX protocol concepts (order types, time‑in‑force, execution reports) and the [transactional outbox pattern](https://microservices.io/patterns/data/transactional-outbox.html)

### How AI was used

- Turning meeting notes into structured documentation and checklists, including this README.
- Brainstorming architecture options and trade‑offs (frameworks, messaging, caching).
- Developing the settlement consumer with an AI‑assisted workflow (AI‑DLC / Superpowers).
- Building the frontend with the agentic framework **Impeccable**.
- Every AI suggestion was reviewed and tested by the team before it was merged.
