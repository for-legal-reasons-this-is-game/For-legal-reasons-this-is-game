import { useInfiniteQuery } from "@tanstack/react-query";
import { api } from "../api";
import { dateTimeOf, groupInt } from "../lib/format";
import { marketPath } from "../lib/router";
import { Empty, ErrorNote } from "./Note";

// The player's own side of every fill, newest first. With `market`, only that market's.
export function MyTrades({ userId, market }: { userId: string; market?: string }) {
    const q = useInfiniteQuery({
        // under "orders" so that placing or cancelling an order refreshes the trades too
        queryKey: ["users", userId, "orders", "trades", market ?? null],
        queryFn: ({ pageParam }) => api.users.trades(userId, { market: market ?? null, limit: 20, cursor: pageParam }),
        initialPageParam: null as string | null,
        getNextPageParam: (last) => last.next_cursor,
        refetchInterval: 5000,
    });

    const items = q.data?.pages.flatMap((p) => p.items) ?? [];
    if (q.isPending) return <p className="dim">Loading your trades…</p>;
    if (q.isError && items.length === 0) return <ErrorNote error={q.error} />;
    if (items.length === 0) return <Empty title="No trades yet">An order of yours shows up here once it fills.</Empty>;
    return (
        <div className="scroll">
            <table className="table rows">
                <thead>
                    <tr>
                        <th>Time</th>
                        {!market && <th>Market</th>}
                        <th>Side</th>
                        <th className="r">Price</th>
                        <th className="r">Size</th>
                        <th className="r">Value</th>
                        <th className="r">Fee paid</th>
                        <th>Role</th>
                    </tr>
                </thead>
                <tbody>
                    {items.map((t) => (
                        // a player on both sides of a trade has one row per order
                        <tr key={`${t.trade_id}-${t.order_id}`}>
                            <td className="dim wide">{dateTimeOf(t.engine_time)}</td>
                            {!market && (
                                <td data-label="Market">
                                    <a href={`#${marketPath(t.market)}`}>{t.market}</a>
                                </td>
                            )}
                            <td data-label="Side" className={t.side === "buy" ? "up" : "down"}>{t.side}</td>
                            <td data-label="Price" className="r">{groupInt(t.price)}</td>
                            <td data-label="Size" className="r">{groupInt(t.base_quantity)}</td>
                            <td data-label="Value" className="r">{groupInt(t.quote_quantity)}</td>
                            <td data-label="Fee paid" className="r">{groupInt(t.fee)}</td>
                            <td data-label="Role" className="dim">{t.is_taker ? "taker" : "maker"}</td>
                        </tr>
                    ))}
                </tbody>
            </table>
            {q.isError && <ErrorNote error={q.error} />}
            {q.hasNextPage && (
                <button className="btn more" disabled={q.isFetchingNextPage} onClick={() => void q.fetchNextPage()}>
                    {q.isFetchingNextPage ? "Loading…" : "Show older"}
                </button>
            )}
        </div>
    );
}
