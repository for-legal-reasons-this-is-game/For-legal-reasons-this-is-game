import type { QueryClient } from "@tanstack/react-query";
import { api } from "@/api";
import type { Order } from "@/types/Order";

const EVERY_MS = 1_000;

// A status or filled amount we haven't seen yet is a change
const stateOf = (order: Order) => `${order.status}/${order.filled_base_quantity}`;

// Since the trading engine sits behind a router (main, end of November 2026), the backend's
// answer to placing or cancelling an order only says the engine has the request. What the
// engine then did (the order filled, waits in the book, was cancelled) reaches the backend a
// moment later, when the event consumer records it.
//
// followOrder asks for the order every second, for up to `seconds`, and gives each new state
// of it to `onChange`, which returns true when it has heard enough. It resolves with the last
// state it saw and whether `onChange` finished it. It runs outside React, so it carries on
// when the component that started it goes away (on a phone, the order sheet closes as soon as
// the order is placed).
export async function followOrder(
    queryClient: QueryClient,
    order: Order,
    onChange: (order: Order) => boolean,
    seconds: number,
): Promise<{ order: Order; done: boolean }> {
    let last = order;
    for (let waited = 0; waited < seconds * 1_000; waited += EVERY_MS) {
        await new Promise((resolve) => setTimeout(resolve, EVERY_MS));
        let current: Order;
        try {
            current = await api.orders.get(order.order_id);
        } catch {
            // no answer this time; the next second asks again
            continue;
        }
        if (stateOf(current) === stateOf(last)) continue;
        last = current;
        refreshAfterOrderChange(queryClient, current);
        if (onChange(current)) return { order: current, done: true };
    }
    return { order: last, done: false };
}

// What changes with an order: the user's and the market's orders (and trades), the order
// itself, and the accounts behind it (placing holds money, a fill moves it, a cancel gives
// the held amount back)
export function refreshAfterOrderChange(queryClient: QueryClient, order: Order) {
    for (const queryKey of [
        ["users", order.user_id, "orders"],
        ["markets", order.market],
        ["orders", order.order_id],
        ["position"],
        ["transfers"],
    ]) {
        void queryClient.invalidateQueries({ queryKey });
    }
}
