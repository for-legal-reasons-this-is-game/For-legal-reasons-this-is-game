// A small client for the backend's API, shared by the seed (run by Node) and the tests (run
// by Playwright). The app's src/api can't be used here: its URLs are relative, for the
// browser, and its imports use the "@/" alias, which Node doesn't know.
import { randomUUID } from "node:crypto";
import type { Account } from "../src/types/Account";
import type { Market } from "../src/types/Market";
import type { Order } from "../src/types/Order";
import type { OrderPayload } from "../src/types/OrderPayload";
import type { Side } from "../src/types/Side";
import type { Ticker } from "../src/types/Ticker";
import type { User } from "../src/types/User";

export const API = "http://127.0.0.1:8000/api/v1";

// Started by e2e/stack.sh. The seed writes into its database, and the tests check that it's
// running before they trust the backend on port 8000 (it could be the dev stack's).
export const PG_CONTAINER = "frontend-e2e-postgres";

type Method = "GET" | "POST" | "PATCH" | "DELETE";

// The status and the body as text, whatever the status
export async function request(method: Method, path: string, body?: unknown) {
    const response = await fetch(API + path, {
        method,
        headers: body === undefined ? undefined : { "Content-Type": "application/json" },
        body: body === undefined ? undefined : JSON.stringify(body),
    });
    return { status: response.status, text: await response.text() };
}

// The parsed body; any status from 300 up throws
export async function api<T>(method: Method, path: string, body?: unknown): Promise<T> {
    const { status, text } = await request(method, path, body);
    if (status >= 300) throw new Error(`${method} ${path} answered ${status}: ${text}`);
    return (text ? JSON.parse(text) : undefined) as T;
}

export const createUser = (name: string) => api<User>("POST", "/users", { name });

export const openAccount = (userId: string, asset: string, name: string) =>
    api<Account>("POST", `/users/${userId}/accounts`, { name, ledger_symbol: asset });

export const deposit = (accountId: string, amount: string) =>
    api("POST", `/accounts/${accountId}/deposit`, {
        idempotency_key: randomUUID(),
        amount,
    });

export type LimitOrder = {
    userId: string;
    market: string;
    baseAccountId: string;
    quoteAccountId: string;
    side: Side;
    quantity: string;
    price: string;
};

// A good-till-cancelled limit order, the only kind the engine takes for now
export const limitOrderPayload = (order: LimitOrder): OrderPayload => ({
    idempotency_key: randomUUID(),
    market: order.market,
    base_account_id: order.baseAccountId,
    quote_account_id: order.quoteAccountId,
    side: order.side,
    order_type: "limit",
    time_in_force: "gtc",
    base_quantity: order.quantity,
    quote_quantity: null,
    limit_price: order.price,
    trigger_price: null,
    trigger_direction: null,
    protection_price: null,
    expire_time: null,
});

// Throws if the backend rejects it, as it does (409) when the accounts can't pay for it
export const placeLimitOrder = (order: LimitOrder) =>
    api<Order>("POST", `/users/${order.userId}/orders`, limitOrderPayload(order));

// A market's last trade price, as the API writes it ("63500.00"). It moves when a test's
// order fills, so tests ask for it instead of remembering it.
export async function lastPrice(symbol: string): Promise<string> {
    const ticker = await api<Ticker>("GET", `/markets/${symbol}/ticker`);
    if (!ticker.last_price) throw new Error(`${symbol} has no trades`);
    return ticker.last_price;
}

// 202: the engine has the cancel, and the order is cancelled once the consumer records it
export const cancelOrder = (userId: string, orderId: string) =>
    api("DELETE", `/users/${userId}/orders/${orderId}`);

const pause = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));

// A new market is "halted" until the engine (the router, now) takes it; the backend retries
export async function waitUntilTrading(symbol: string, seconds = 30) {
    for (let i = 0; i < seconds * 4; i++) {
        const market = await api<Market>("GET", `/markets/${symbol}`);
        if (market.status === "trading") return market;
        await pause(250);
    }
    throw new Error(`${symbol} didn't start trading within ${seconds} seconds`);
}

// What the engine does with an order reaches the backend through the consumer, a moment
// after the request: waits until the order is as `wanted` says (its status and filled
// amount, typically)
export async function waitForOrder(
    orderId: string,
    what: string,
    wanted: (order: Order) => boolean,
    seconds = 20,
) {
    let order: Order | undefined;
    for (let i = 0; i < seconds * 4; i++) {
        order = await api<Order>("GET", `/orders/${orderId}`);
        if (wanted(order)) return order;
        await pause(250);
    }
    throw new Error(
        `Order ${orderId} wasn't ${what} within ${seconds} seconds (status ${order?.status}, ` +
            `${order?.filled_base_quantity} filled). Is its market's engine running?`,
    );
}
