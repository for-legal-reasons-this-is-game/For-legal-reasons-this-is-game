# The trading contract

How the backend, router, trading engine and consumer use the gRPC contract in
`proto/`. This describes what the code does today. Things the `.proto` files
define but nobody implements are listed under [Not implemented](#not-implemented).

## Who talks to whom

```
backend ──gRPC TradingEngine──► router ──Redis list──► engine ──gRPC EventConsumer──► consumer
```

| Component | Code | Owns |
|---|---|---|
| Backend | `backend/` | Validation, market rules, reservations, refunds of orders refused before the engine. |
| Router | `trading_engine_router/` | Queueing commands per market and asking for an engine. |
| Engine | `tradingengine/` | The order book, matching and order state of one market. |
| Consumer | `backend/src/consumer/` | Settling trades and recording order state. |

The engine never touches money. The backend never decides matching outcomes. The
backend makes decisions only from data it writes itself, never from the engine's
event stream.

## Rules for every component

- Use integers only. Every amount is in the smallest unit of its asset; the scale
  comes from `Market`: `base_decimals`, `quote_decimals`, `price_decimals`.
- `quote = price × base_qty / 10^(price_decimals + base_decimals − quote_decimals)`,
  multiplied in 256 bits and **rounded down**.
- An absent `Uint128` or `Id` field is not zero.
- prost decodes an unknown enum number as `Unspecified`.

## Backend

### Placing an order

1. Check the request shape: exactly one quantity (market and stop-market buys use
   quote, everything else base), and `limit_price`, trigger fields and
   `expire_time` only where the order type needs them.
2. Check the market rules, which the engine does not: the market is `trading`,
   both assets are enabled, the user owns both accounts, minimum sizes, quantity
   and price steps.
3. Compute the reservation. A sell reserves `base_quantity`. A buy reserves the
   quote amount plus `ceil(amount × max(maker_fee_bps, taker_fee_bps) / 10000)`.
4. Insert the order and its `order_outbox` row in one transaction. The
   `idempotency_key` comes from the client: the same key with the same order
   returns that order, with a different order it returns 409.
5. Advance the order (`advance_order` in `v1.rs`). `submission` says where it is:

| `submission` | Next step |
|---|---|
| `reserving` | Create the hold account (id = `order_id`) and move the reservation into it. No funds or a closed account: `rejected`. |
| `sent` | Send `PlaceOrder`. |
| `accepted` | Done. The consumer writes status and fills from here on. |
| `rejected` | If the engine refused it, refund the hold account. |

An order that cannot finish a step stays where it is, and the order relay
(`relay.rs`) retries it.

### Handling command responses

The router answers `PlaceOrder` and `CancelOrder` as soon as the command is
queued, with `reject_reason` unspecified and no status or fills. So:

- A `PlaceOrder` response means "accepted for processing", and nothing more.
- A transport error or a timeout is retried with the **same** `command_id`.
- The engine's real answer **never reaches the backend**. An order the engine
  rejects produces no events, so it keeps `submission = accepted`, no status,
  and its money stays in the hold account.

The backend still handles a response with a `reject_reason` (refund and
`rejected`), which only the tests' fake engine sends today.

A command response never changes an order's `status` or filled amounts. Only the
consumer writes those.

### Cancelling

`DELETE /api/v1/users/{user_id}/orders/{order_id}` works only on an accepted order
that has not ended. It sends one `CancelOrder` with a new `command_id` and answers
202. The result arrives through the consumer.

### Markets

Creating a market sends `SetMarket` with the symbol, the three decimals and the
fee account. The market stays `halted` until the call succeeds, then becomes
`trading`; the market relay retries. Minimums, steps, fee rates and status live
only in Postgres.

## Router

- `SetMarket`, `PlaceOrder` and `CancelOrder` are encoded as an `EngineCommand`
  and pushed to the Redis list `task:pending:<market>`.
- If the market is not in the set `task:active`, its name is added to the list
  `task:to_be_created` (once). KEDA starts engine pods from the length of that
  list.
- `CancelOrders` and `ModifyOrder` return `unimplemented`.

## Engine

### Life of an instance

One process serves one market for one turn.

1. Take a market name from `task:to_be_created` (`BLPOP`, up to 10 s). The pop is
   atomic.
2. Load the market, book, command cache, event history and `sequence` from Redis
   (`engine:<market>:store:*`).
3. Add the market to `task:active`, start sending events, serve a gRPC health
   check on port 50051.
4. Pop commands from `task:pending:<market>`.
5. Exit after 5 s without a command, or after 30 s. On the way out, remove the
   market from `task:active`, and ask for a new engine if commands are waiting.

Step 5 is the only place the market leaves `task:active`. A process that crashes
or is killed leaves it there, and the router then asks for no new engine.

### Handling a command

For each command: check the command cache, run it, save every change to Redis in
one `MULTI`/`EXEC`, and only then hand the events to the sender and write the
answer. Nothing leaves the engine before the state it depends on is saved.

| Command cache | Action |
|---|---|
| `command_id` known, same request | Return the stored response. No events. |
| `command_id` known, different request | `DUPLICATE_COMMAND`. |
| `command_id` new | Run the command and store its response, rejections too. |

The cache keeps the last 100,000 commands and is saved with the rest of the
state. `SetMarket` is not cached; repeating it is safe.

`SetMarket` creates a market or reconfigures it. It rejects an empty symbol,
decimals that give an exponent outside 0–38 or a missing fee account
(`BAD_DEFINITION`), and a change of decimals while the book has orders
(`HAS_OPEN_ORDERS`).

### Validating a place command

A rejected command creates no order and no events. The checks run in this order
(`place.rs`):

| Condition | Reject reason |
|---|---|
| The market doesn't exist | `UNKNOWN_MARKET` |
| A required id, `side`, `type`, `time_in_force` or the amount is missing | `BAD_ORDER_PARAMS` |
| Wrong amount arm for the order type and side | `BAD_ORDER_PARAMS` |
| Quantity is zero | `BAD_QUANTITY` |
| A price that was sent is zero | `BAD_PRICE` |
| `limit_price`, trigger fields, `expire_time` or `protection_price` don't match the order type | `BAD_ORDER_PARAMS` |
| Anything but a GTC limit order | `UNSUPPORTED` |
| The quote value doesn't fit in 128 bits | `BAD_QUANTITY` |
| `order_id` is already in the book | `BAD_ORDER_PARAMS` |

### Validating a cancel or modify command

Modify is not implemented. For a cancel (`cancel.rs`):

| Condition | Reject reason |
|---|---|
| `market_symbol` is empty or unknown | `UNKNOWN_MARKET` |
| `order_id`, `command_id` or `account_holder` is missing | `BAD_ORDER_PARAMS` |
| `account_holder` doesn't own the order | `NOT_ORDER_OWNER` |
| The order is not in the book, because it never was or it already ended | `UNKNOWN_ORDER` |

### Matching

- Price, then time. Each fill is at the resting order's price.
- **Self-trade:** the incoming order skips the holder's own resting orders, which
  stay as they are. It can still fill against others. If anything was skipped,
  the rest of the incoming order is cancelled with `SELF_TRADE`.
- Otherwise what is left rests in the book.
- Each fill's quote amount is rounded down.
- **Fees are always 0** (`events.rs`). The rates arrive on `PlaceOrder` and the
  fee account on `SetMarket`, but no fee is computed yet.

### Events

| Command | Events, in order |
|---|---|
| Place | `NEW` report; then for each fill one `TradeSettlement`, the buyer's `TRADE` report and the seller's `TRADE` report; then a `CANCELLED` report if self-trade prevention stopped it. |
| Cancel | One `CANCELLED` report with `USER_REQUEST`. |

- A settlement comes before the reports that reflect it.
- Every report carries the order's full current totals.
- `sequence` increases by 1 per item and survives restarts.
- `trade_id` is a UUIDv7, increasing within one process.

### Event stream

- The engine is the client: it calls `EventConsumer.PublishEvents` and keeps the
  stream open.
- Every connection first sends the whole retained history, then live events. The
  history is the last **10,000** events (`EVENT_HISTORY_CAPACITY`).
- A broken stream is retried with a wait that doubles from 100 ms to 10 s.
- HTTP/2 keepalive: ping every 20 s, 10 s to answer.
- A slow or missing consumer never blocks matching.

Nobody acknowledges events. If the consumer is down long enough for events to
leave the history, those trades are never settled.

## Consumer

How events are validated, settled and recorded is described in
[`backend/src/consumer/GROUND_TRUTH.md`](../backend/src/consumer/GROUND_TRUTH.md).

## Not implemented

- Market, stop-limit and stop-market orders; GTD, IOC and FOK.
- `ModifyOrder` and `CancelOrders`.
- Fee calculation.
- `REJECT_REASON_INTERNAL_ERROR`: the engine has no signal or panic handler.
- A reply path from the engine to the backend (`EngineCommand.reply_to` is empty).

## Changing the contract

- Never change or reuse a field number. Mark a removed field `reserved`.
- Only add fields and enum values. Never repurpose an existing one.
- Every enum keeps its `_UNSPECIFIED = 0` value.
- Create a `trading.v2` package only for a change that can't be made by adding
  fields.
