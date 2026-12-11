# Backend boundaries and responsibilities

What each component of the trading system is responsible for, which component
owns which data, and the rules that keep them apart.

The detail of the gRPC contract is in [`proto/how_to_use.md`](../proto/how_to_use.md),
and of settlement in
[`backend/src/consumer/GROUND_TRUTH.md`](../backend/src/consumer/GROUND_TRUTH.md).

## Goal

| Concern | Owner |
|---|---|
| Transport and access control | Backend |
| Money | Backend and consumer, stored in TigerBeetle |
| Market outcomes: the order book, matching, order state | Trading engine |

HTTP code can't change trading outcomes, and the engine can't move money.

## Components

| Component | Location | Description |
|---|---|---|
| Backend | `backend/` | The REST and WebSocket API (Rust, axum). Login, validation, reservations. |
| Consumer | `backend/src/consumer/`, `backend/src/bin/consumer.rs` | A second binary of the backend crate. Settles the engines' events. |
| Router | `trading_engine_router/` | gRPC server that queues engine commands per market in Redis. |
| Trading engine | `tradingengine/` | Matches the orders of one market. One short-lived pod per market. |
| gRPC contract | `proto/` | Protobuf definitions, compiled into the `proto` crate. |
| Postgres | `k8s/postgress_backend_*` | Users, accounts, ledgers, markets, orders, trades, rewards. Schema in `backend/migrations/`. |
| TigerBeetle | `tigerbeetle/` | Balances and transfers. Three replicas. |
| Redis | `k8s/redis_*` | One for login sessions, one for the engines' queues and state. |
| Frontend | `frontend/` | React app served by nginx, which forwards `/api` to the backend. |

## Backend

### Owns

- Authentication (Keycloak), sessions and permissions.
- Request validation, including the market rules the engine doesn't check:
  minimum sizes, quantity and price steps, market status.
- REST endpoints, WebSocket connections and pagination.
- Reserving funds before an order reaches the engine.
- Deposits, welcome bonus, daily rewards and quests.
- Market configuration: markets, fee rates, minimums, steps and status.
- The database schema and migrations.
- Finishing interrupted work, through three outbox relays (accounts, orders,
  markets).

### Doesn't own

- Matching, price formation or order state.

The backend can reject a request, but it can't decide which trades happen.

## Consumer

- Receives every engine's event stream.
- Moves the money of each trade in TigerBeetle and refunds what an ended order
  didn't use.
- Is the only writer of `trades` and of the engine-owned columns of `orders`
  (status, cancel reason, filled amounts).
- Notifies the backend of new trades with `pg_notify`, which feeds the WebSocket.
- Runs as exactly one instance, guarded by a Postgres advisory lock.

## Trading engine

### Owns

- The order book, matching and trade execution.
- Order state, reported in `ExecutionReport` messages.
- Idempotency of commands, using `command_id`.
- Its saved state and event history in Redis.

### Doesn't own

- Money, balances, or checks on whether a user can pay.
- Market configuration, minimums, steps or market status.
- HTTP, WebSockets, sessions or tokens.

Only GTC limit orders and cancels are implemented, and no fees are computed yet.

If changing code can change which trades happen, the code belongs in the engine.
If changing code can change where money goes, it belongs in the backend or the
consumer.

## Data ownership

| Data | System of record | Written by |
|---|---|---|
| Balances and transfers | TigerBeetle | Backend, consumer |
| Users, accounts, ledgers, markets, rewards | Postgres | Backend |
| Order book and live order state | Engine, saved to Redis | Engine |
| Orders as placed | Postgres | Backend |
| Order status, fills and trades | Postgres | Consumer |
| Event history, command cache | Redis | Engine |
| Sessions | Redis | Backend |

## Frontend

- Owns the user interface, calling the REST API, the WebSocket subscription and
  client-side caching.
- Generates an `idempotency_key` for each order and deposit, so a retry doesn't
  create a duplicate.
- Doesn't own any trading logic or authoritative balances.
- Takes its API types from `frontend/src/types`, copies of what
  `cargo test export_bindings` generates from the Rust structs.

## Order flow

1. The client posts the order to the backend.
2. The backend checks permissions and market rules, and saves the order with an
   outbox row.
3. It creates the order's hold account in TigerBeetle and moves the reservation
   into it.
4. It sends `PlaceOrder` to the router, which queues it and asks for an engine if
   the market has none.
5. The engine matches the order, saves its state and streams events to the
   consumer.
6. The consumer settles the money, records trades and order state, and notifies
   the backend.
7. The backend pushes new trades to the WebSockets of that market.

## Boundary rules

- Only the engine executes trades and changes order state.
- The backend and the consumer move money; the engine never does.
- The backend decides only from data it writes itself, never from the engine's
  event stream.
- The `proto` crate contains no network or database code.
