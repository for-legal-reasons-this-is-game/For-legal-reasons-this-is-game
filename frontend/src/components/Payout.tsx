import { useEffect, useRef, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { api } from "../api";
import { money, trimDecimals } from "../lib/format";
import type { UserTrade } from "../types/UserTrade";
import { ChipFace } from "./Chips";
import "./Payout.css";

const SHOW_MS = 5000;
const key = (t: UserTrade) => `${t.trade_id}-${t.order_id}`;

// Throws a party for every fill, whether or not it was a good idea. Watches the player's own trades
// on every page. The first answer is only a baseline, so old trades are never celebrated.
// Nothing here blocks the page: only the button takes clicks.
export function Payout({ userId }: { userId: string }) {
    const q = useQuery({
        // under "orders" so that placing an order asks again right away
        queryKey: ["users", userId, "orders", "payout"],
        queryFn: () => api.users.trades(userId, { market: null, limit: 20, cursor: null }),
        refetchInterval: 3000,
    });
    const seen = useRef<Set<string> | null>(null);
    const [fills, setFills] = useState<UserTrade[]>([]);

    useEffect(() => {
        const items = q.data?.items;
        if (!items) return;
        const fresh = seen.current ? items.filter((t) => !seen.current!.has(key(t))) : [];
        seen.current = new Set([...(seen.current ?? []), ...items.map(key)]);
        if (fresh.length > 0) setFills(fresh);
    }, [q.data]);

    useEffect(() => {
        if (fills.length === 0) return;
        const timer = window.setTimeout(() => setFills([]), SHOW_MS);
        const onKey = (e: KeyboardEvent) => e.key === "Escape" && setFills([]);
        window.addEventListener("keydown", onKey);
        return () => {
            window.clearTimeout(timer);
            window.removeEventListener("keydown", onKey);
        };
    }, [fills]);

    if (fills.length === 0) return null;
    const first = fills[0];
    const [asset, currency] = first.market.split(/[-/]/);
    const bought = first.side === "buy";
    return (
        <div className="payout" role="status">
            <div className="payout-rain" aria-hidden="true" key={key(first)}>
                {Array.from({ length: 34 }, (_, i) => (
                    <i
                        key={i}
                        style={{
                            left: `${(i * 29 + 7) % 100}%`,
                            animationDelay: `${(i * 137) % 1400}ms`,
                            animationDuration: `${1600 + ((i * 211) % 1200)}ms`,
                            width: `${2 + ((i * 7) % 5) * 0.5}rem`,
                        }}>
                        <ChipFace className={i % 3 === 0 ? "amber" : ""} />
                    </i>
                ))}
            </div>
            <div className="payout-card board">
                <p className="payout-shout">{bought ? "You’re in!" : "Cashed out!"}</p>
                <p className="payout-sum">
                    {bought ? "+" : "−"}
                    {trimDecimals(first.base_quantity, 6)} {asset}
                </p>
                <p>
                    {bought ? "for" : "and took"} {money(first.quote_quantity, 2)} {currency}
                    {fills.length > 1 ? `, plus ${fills.length - 1} more ${fills.length === 2 ? "fill" : "fills"}` : ""}
                </p>
                <p className="fine">Whether that counts as winning is not our department.</p>
                <button className="btn btn-go" onClick={() => setFills([])}>
                    Keep playing
                </button>
            </div>
        </div>
    );
}
