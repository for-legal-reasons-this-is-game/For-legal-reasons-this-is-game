import { useQueries, useQuery } from "@tanstack/react-query";
import { api } from "../api";
import { direction, money, percent } from "../lib/format";
import { marketPath } from "../lib/router";

// Every open market, scrolling forever. Shares the query cache with the home page, so it costs no
// extra requests. Hidden entirely when there is nothing to show.
export function Tape() {
    const markets = useQuery({ queryKey: ["markets"], queryFn: api.markets.list, refetchInterval: 30_000 });
    const list = markets.data ?? [];
    const tickers = useQueries({
        queries: list.map((m) => ({
            queryKey: ["markets", m.symbol, "ticker"],
            queryFn: () => api.markets.ticker(m.symbol),
            // every page carries the tape, so it asks less often than the pages that show one market
            refetchInterval: 15_000,
        })),
    });
    if (list.length === 0) return null;

    const render = (prefix: string) =>
        list.map((m, i) => {
        const t = tickers[i]?.data;
        const dir = direction(t?.change_percent);
        return (
            <a key={`${prefix}${m.symbol}`} href={`#${marketPath(m.symbol)}`}>
                <span className="sym">{m.symbol}</span>
                <span className="px">{money(t?.last_price, m.price_decimals)}</span>
                <span className={`chg ${dir}`}>
                    <span className={dir}>{percent(t?.change_percent)}</span>
                </span>
            </a>
        );
    });
    // Two sets side by side; the track slides by half its width and loops without a seam.
    const copies = Math.max(1, Math.ceil(8 / list.length));
    const set = (prefix: string) => Array.from({ length: copies }, (_, c) => render(`${prefix}${c}`));
    return (
        <div className="tape board" aria-label="Market tape" role="region">
            {/* same speed however many markets there are */}
            <div className="tape-track" style={{ animationDuration: `${list.length * copies * 5}s` }}>
                <div className="tape-set">{set("a")}</div>
                <div className="tape-set" aria-hidden="true">
                    {set("b")}
                </div>
            </div>
        </div>
    );
}
