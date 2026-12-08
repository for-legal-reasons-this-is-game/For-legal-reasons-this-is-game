import { useQuery } from "@tanstack/react-query";
import { api } from "../api";
import type { BookLevel } from "../types/BookLevel";
import type { Market } from "../types/Market";
import { money, trimDecimals } from "../lib/format";
import { Empty, ErrorNote } from "./Note";
import "./OrderBook.css";

const DEPTH = 8;

type Row = BookLevel & { total: number };

// Adds up the quantities going away from the middle: levels arrive best price first.
function runningTotals(levels: BookLevel[]): Row[] {
    return levels.reduce<Row[]>((rows, l) => [...rows, { ...l, total: (rows.at(-1)?.total ?? 0) + Number(l.quantity) }], []);
}

// One side of the book. The bar behind a row is everything from the best price up to that row,
// as a share of the deeper side.
function Levels({ levels, side, decimals, max }: { levels: Row[]; side: "up" | "down"; decimals: number; max: number }) {
    return (
        <tbody className={`book-${side}`}>
            {levels.map((l) => (
                <tr key={l.price} style={{ "--share": `${(l.total / max) * 100}%` } as React.CSSProperties}>
                    <td className={side}>{money(l.price, decimals)}</td>
                    <td className="r">{trimDecimals(l.quantity, 6)}</td>
                </tr>
            ))}
        </tbody>
    );
}

export function OrderBook({ market }: { market: Market }) {
    const q = useQuery({
        queryKey: ["markets", market.symbol, "book"],
        queryFn: () => api.markets.book(market.symbol, { depth: DEPTH }),
        refetchInterval: 3000,
    });
    if (q.isPending) return <p className="dim">Reading the book…</p>;
    if (!q.data) return <ErrorNote error={q.error} />;

    const { bids, asks } = q.data;
    if (bids.length === 0 && asks.length === 0)
        return <Empty title="The book is empty">Nobody is waiting to buy or sell. A limit order would be first.</Empty>;

    const [buys, sells] = [runningTotals(bids), runningTotals(asks)];
    const max = Math.max(buys.at(-1)?.total ?? 0, sells.at(-1)?.total ?? 0);
    const spread = bids[0] && asks[0] ? Number(asks[0].price) - Number(bids[0].price) : null;
    return (
        <table className="table book">
            <thead>
                <tr>
                    <th>Price ({market.quote_asset.symbol})</th>
                    <th className="r">Size ({market.base_asset.symbol})</th>
                </tr>
            </thead>
            {/* the best ask sits just above the spread, so the list is read from the middle out */}
            <Levels levels={[...sells].reverse()} side="down" decimals={market.price_decimals} max={max} />
            <tbody>
                <tr className="book-spread">
                    <td colSpan={2}>
                        {spread === null
                            ? `No ${bids.length === 0 ? "buyers" : "sellers"} right now`
                            : `Spread ${money(spread.toFixed(market.price_decimals), market.price_decimals)}`}
                    </td>
                </tr>
            </tbody>
            <Levels levels={buys} side="up" decimals={market.price_decimals} max={max} />
        </table>
    );
}
