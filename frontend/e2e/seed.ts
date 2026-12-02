// The test data, added by e2e/stack.sh once the backend is up. Node runs this TypeScript
// file directly (since v22.18), so it only uses syntax Node can strip.
//
// Through the API, with the trading engine and the event consumer doing the rest: the ETH
// ledger (the backend makes USD, EUR and BTC itself), the BTC-USD and ETH-USD markets, the
// users alice, bob and carol with BTC, USD and ETH accounts, deposits for alice and bob,
// alice's orders in every state (three of bob's sells fill part of one, and she cancels
// another) and a sell of bob's. Then straight into Postgres, because the engine can't trade
// in the past: two days of BTC-USD trades between a buy of carol's and a sell of bob's.
// SEED_FILE gets the IDs.
import { execFileSync } from "node:child_process";
import { randomUUID } from "node:crypto";
import { renameSync, writeFileSync } from "node:fs";
import type { MarketPayload } from "../src/types/MarketPayload";
import type { OrderPage } from "../src/types/OrderPage";
import type { Side } from "../src/types/Side";
import {
    PG_CONTAINER,
    api,
    cancelOrder,
    createUser,
    deposit,
    lastPrice,
    limitOrderPayload,
    openAccount,
    placeLimitOrder,
    request,
    waitForOrder,
    waitUntilTrading,
    type LimitOrder,
} from "./api.ts";
import { SEED_FILE, type Seed, type SeededUser } from "./seed-file.ts";

const MINUTE = 60_000;
const HOUR = 60 * MINUTE;
// the history ends before anything the engine trades now
const START = Date.now() - (Date.now() % 1000);

for (const [symbol, name, decimals] of [
    ["BTC", "Bitcoin", 8],
    ["USD", "US Dollar", 2],
    ["ETH", "Ether", 8],
] as const) {
    const { status, text } = await request("POST", "/ledgers", {
        symbol,
        name,
        decimals,
    });
    // 409: the backend made it already
    if (status >= 300 && status !== 409) {
        throw new Error(`POST /ledgers (${symbol}) answered ${status}: ${text}`);
    }
    await api("PATCH", `/ledgers/${symbol}`, { enabled: true });
}

// e2e/stack.sh runs an engine for each of these
const markets: MarketPayload[] = [
    {
        symbol: "BTC-USD",
        base_ledger_symbol: "BTC",
        quote_ledger_symbol: "USD",
        price_decimals: 2,
        min_base_quantity: "0.0001",
        min_quote_quantity: "10",
        quantity_step: "0.0001",
        price_step: "0.01",
        maker_fee_bps: 10,
        taker_fee_bps: 30,
    },
    {
        symbol: "ETH-USD",
        base_ledger_symbol: "ETH",
        quote_ledger_symbol: "USD",
        price_decimals: 2,
        min_base_quantity: "0.001",
        min_quote_quantity: "10",
        quantity_step: "0.001",
        price_step: "0.01",
        maker_fee_bps: 10,
        taker_fee_bps: 30,
    },
];
for (const market of markets) {
    await api("POST", "/markets", market);
    await waitUntilTrading(market.symbol);
}

async function seedUser(name: string): Promise<SeededUser> {
    const user = await createUser(name);
    const title = name[0].toUpperCase() + name.slice(1);
    const accounts = { BTC: "", USD: "", ETH: "" };
    for (const asset of ["BTC", "USD", "ETH"] as const) {
        const account = await openAccount(user.user_id, asset, `${title} ${asset}`);
        accounts[asset] = account.account_id;
    }
    return { id: user.user_id, name, accounts };
}
const alice = await seedUser("alice");
const bob = await seedUser("bob");
const carol = await seedUser("carol");

await deposit(alice.accounts.USD, "100000.00");
await deposit(alice.accounts.BTC, "2.00000000");
await deposit(bob.accounts.USD, "50000.00");
await deposit(bob.accounts.BTC, "5.00000000");
await deposit(bob.accounts.ETH, "20.00000000");

const limitOrder = (
    user: SeededUser,
    side: Side,
    quantity: string,
    price: string,
    base: "BTC" | "ETH" = "BTC",
): LimitOrder => ({
    userId: user.id,
    market: `${base}-USD`,
    baseAccountId: user.accounts[base],
    quoteAccountId: user.accounts.USD,
    side,
    quantity,
    price,
});
const place = async (order: LimitOrder) => (await placeLimitOrder(order)).order_id;
const waiting = (orderId: string) =>
    waitForOrder(orderId, "in the order book", (order) => order.status === "new");

// alice's buy of 0.1 BTC, 0.06 of it filled by three of bob's sells at her price
const partlyFilled = await place(limitOrder(alice, "buy", "0.1000", "63500.00"));
await waiting(partlyFilled);
for (const quantity of ["0.0200", "0.0300", "0.0100"]) {
    await place(limitOrder(bob, "sell", quantity, "63500.00"));
}
await waitForOrder(
    partlyFilled,
    "0.06 BTC filled",
    (order) =>
        order.status === "partially_filled" &&
        Number(order.filled_base_quantity) === 0.06,
);

// alice's buy of 0.05 BTC, which she cancels
const cancelled = await place(limitOrder(alice, "buy", "0.0500", "62000.00"));
await waiting(cancelled);
await cancelOrder(alice.id, cancelled);
await waitForOrder(cancelled, "cancelled", (order) => order.status === "cancelled");

// orders that wait in the book: none of them cross
const openSell = await place(limitOrder(alice, "sell", "0.2500", "66000.00"));
const ethBuy = await place(limitOrder(alice, "buy", "1.000", "3000.00", "ETH"));
const bobSell = await place(limitOrder(bob, "sell", "0.0500", "67000.00"));
for (const orderId of [openSell, ethBuy, bobSell]) await waiting(orderId);

// More than alice's USD can hold for: the backend keeps it as rejected and answers 409
// without a body, so it's found in her orders
const tooBig = limitOrderPayload(limitOrder(alice, "buy", "50.0000", "63000.00"));
const answer = await request("POST", `/users/${alice.id}/orders`, tooBig);
if (answer.status !== 409) {
    throw new Error(
        `The order that's too big answered ${answer.status}, not 409: ${answer.text}`,
    );
}
const aliceOrders = await api<OrderPage>("GET", `/users/${alice.id}/orders?limit=20`);
const rejected = aliceOrders.items.find((o) => o.submission === "rejected")?.order_id;
if (!rejected) throw new Error("The rejected order isn't in alice's orders");
const orders = { partlyFilled, cancelled, openSell, ethBuy, rejected };

// A small seeded random number generator (mulberry32), so every run gets the same trades
let state = 7;
function random() {
    state = (state + 0x6d2b79f5) | 0;
    let t = Math.imul(state ^ (state >>> 15), 1 | state);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
}
const between = (low: number, high: number) =>
    low + Math.floor(random() * (high - low + 1));
const pick = <T>(items: readonly T[]) => items[Math.floor(random() * items.length)];

// A trade every 30 to 90 seconds over the last 4 hours, every 5 to 15 minutes before that,
// over 2 days in all. Prices are in cents and amounts in satoshis (1e-8 BTC), as stored.
const times: number[] = [];
let time = START - 30_000;
while (time > START - 4 * HOUR) {
    times.push(time);
    time -= between(30, 90) * 1000;
}
while (time > START - 48 * HOUR) {
    times.push(time);
    time -= between(5, 15) * MINUTE;
}
times.reverse();

type Fill = {
    time: number;
    price: number;
    base: number;
    quote: number;
    takerSide: 1 | 2;
};
let price = 6_420_000;
const history: Fill[] = times.map((time) => {
    price = Math.max(100, price + between(-9000, 9400));
    const base = pick([10_000, 25_000, 50_000, 120_000, 300_000]);
    return {
        time,
        price,
        base,
        quote: Math.floor((price * base) / 1e8),
        takerSide: pick([1, 2]),
    };
});

const sum = (items: Fill[], key: "base" | "quote") =>
    items.reduce((a, f) => a + f[key], 0);
// the taker pays 30 basis points, the maker 10
const fee = (fill: Fill, side: 1 | 2) =>
    Math.floor((fill.quote * (fill.takerSide === side ? 30 : 10)) / 10_000);
const iso = (time: number) => new Date(time).toISOString();
const MARKET_ID = "(SELECT market_id FROM markets WHERE symbol = 'BTC-USD')";

const historyBuy = randomUUID();
const historySell = randomUUID();
// A limit order that filled completely: a buy's limit is at least every fill's price, a
// sell's at most
const historyOrder = (orderId: string, user: SeededUser, side: 1 | 2) => {
    const prices = history.map((fill) => fill.price);
    const limit = side === 1 ? Math.max(...prices) : Math.min(...prices);
    return (
        "INSERT INTO orders (order_id, idempotency_key, command_id, user_id, market_id, " +
        "base_account_id, quote_account_id, side, order_type, time_in_force, base_quantity, " +
        "limit_price, maker_fee_bps, taker_fee_bps, reserved_amount, submission, status, " +
        "filled_base_quantity, filled_quote_quantity, created_at) VALUES (" +
        `'${orderId}', '${randomUUID()}', '${randomUUID()}', '${user.id}', ${MARKET_ID}, ` +
        `'${user.accounts.BTC}', '${user.accounts.USD}', ${side}, 1, 1, ` +
        `${sum(history, "base")}, ${limit}, 10, 30, 0, 'accepted', 3, ` +
        `${sum(history, "base")}, ${sum(history, "quote")}, '${iso(times[0] - MINUTE)}');`
    );
};
const trade = (fill: Fill) =>
    "INSERT INTO trades (trade_id, market_id, buyer_order_id, seller_order_id, price, " +
    "base_quantity, quote_quantity, buyer_fee, seller_fee, taker_side, engine_time) VALUES (" +
    `'${randomUUID()}', ${MARKET_ID}, '${historyBuy}', '${historySell}', ${fill.price}, ` +
    `${fill.base}, ${fill.quote}, ${fee(fill, 1)}, ${fee(fill, 2)}, ${fill.takerSide}, ` +
    `'${iso(fill.time)}');`;

const sql = [
    "BEGIN;",
    historyOrder(historyBuy, carol, 1),
    historyOrder(historySell, bob, 2),
    ...history.map(trade),
    "COMMIT;",
].join("\n");
execFileSync(
    "docker",
    ["exec", "-i", PG_CONTAINER, "psql", "-q", "-U", "postgres", "-v", "ON_ERROR_STOP=1"],
    { input: sql, stdio: ["pipe", "ignore", "inherit"] },
);

const seed: Seed = { users: { alice, bob, carol }, orders, historyBuy };
// written whole and then renamed, so the tests never read half a file
const partial = new URL("./.stack/seed.json.partial", import.meta.url);
writeFileSync(partial, JSON.stringify(seed, null, 2));
renameSync(partial, SEED_FILE);
// the last trade is one of bob's sells to alice, which the engine made just now
console.log(
    `e2e stack: added alice, bob and carol, their orders (the engine filled and cancelled ` +
        `some), and ${history.length} BTC-USD trades over two days (last price ` +
        `${await lastPrice("BTC-USD")})`,
);
