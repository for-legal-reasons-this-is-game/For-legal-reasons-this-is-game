import { useQueries, useQuery } from "@tanstack/react-query";
import { api } from "../api";
import type { WalletAccount } from "../lib/accounts";
import { money } from "../lib/format";
import { Reels } from "./Reels";
import { Panel } from "../ui/Panel";

// Everything the player holds, priced at the latest trades in whichever currency the most markets
// are quoted in. Display only: assets with no market in that currency are listed, not guessed.
export function Pile({ accounts }: { accounts: WalletAccount[] }) {
    const markets = useQuery({ queryKey: ["markets"], queryFn: api.markets.list });
    const list = markets.data ?? [];
    const quotes = list.map((m) => m.quote_asset.symbol);
    const currency = [...quotes].sort((a, b) => quotes.filter((q) => q === b).length - quotes.filter((q) => q === a).length)[0];

    const positions = useQueries({
        queries: accounts.map((a) => ({
            queryKey: ["accounts", a.account_id, "position"],
            queryFn: () => api.accounts.position(a.account_id),
            refetchInterval: 8000,
        })),
    });
    const marketOf = (symbol: string | null) => list.find((m) => m.base_asset.symbol === symbol && m.quote_asset.symbol === currency);
    const priced = accounts.map((a) => marketOf(a.symbol));
    const tickers = useQueries({
        queries: priced.map((m) => ({
            queryKey: ["markets", m?.symbol ?? "none", "ticker"],
            queryFn: () => api.markets.ticker(m!.symbol),
            enabled: !!m,
        })),
    });
    const waiting = markets.isPending || positions.some((p) => p.isPending) || tickers.some((t, i) => priced[i] && t.isPending);
    if (waiting || !currency) return null;

    const rows = accounts.map((a, i) => {
        const balance = Number(positions[i].data?.net_posted ?? 0);
        const price = a.symbol === currency ? 1 : Number(tickers[i].data?.last_price ?? NaN);
        return { symbol: a.symbol ?? "?", value: balance * price, held: balance };
    });
    const counted = rows.filter((r) => Number.isFinite(r.value));
    const total = counted.reduce((sum, r) => sum + r.value, 0);
    const unpriced = rows.filter((r) => !Number.isFinite(r.value) && r.held !== 0).map((r) => r.symbol);
    return (
        <Panel as="section" board className="pile" aria-label="Your pile">
            <div>
                <h2>If you could cash out. You can’t.</h2>
                <Reels value={money(total.toFixed(2), 2)} />
                <span className="pile-cur">{currency}</span>
                {unpriced.length > 0 && <p className="fine">Not counted, no {currency} price: {unpriced.join(", ")}.</p>}
            </div>
            <ul className="pile-split">
                {[...counted]
                    .sort((a, b) => b.value - a.value)
                    .map((r) => (
                        <li key={r.symbol}>
                            <b>{r.symbol}</b>
                            <span className="pile-bar">
                                <i style={{ width: `${total > 0 ? (r.value / total) * 100 : 0}%` }} />
                            </span>
                            <span>{total > 0 ? Math.round((r.value / total) * 100) : 0}%</span>
                        </li>
                    ))}
            </ul>
        </Panel>
    );
}
