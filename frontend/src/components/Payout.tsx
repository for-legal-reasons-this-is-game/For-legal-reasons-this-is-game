import { useEffect, useRef, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { api } from "../api";
import { money, trimDecimals } from "../lib/format";
import type { UserTrade } from "../types/UserTrade";
import { Party } from "./Party";

const key = (t: UserTrade) => `${t.trade_id}-${t.order_id}`;

// Throws a party for every fill, whether or not it was a good idea. Watches the player's own trades
// on every page. The first answer is only a baseline, so old trades are never celebrated.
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

    if (fills.length === 0) return null;
    const first = fills[0];
    const [asset, currency] = first.market.split(/[-/]/);
    const bought = first.side === "buy";
    return (
        <Party
            key={key(first)}
            shout={bought ? "You’re in!" : "Cashed out!"}
            sum={`${bought ? "+" : "−"}${trimDecimals(first.base_quantity, 6)} ${asset}`}
            onClose={() => setFills([])}>
            <p>
                {bought ? "for" : "and took"} {money(first.quote_quantity, 2)} {currency}
                {fills.length > 1 ? `, plus ${fills.length - 1} more ${fills.length === 2 ? "fill" : "fills"}` : ""}
            </p>
            <p className="fine">Whether that counts as winning is not our department.</p>
        </Party>
    );
}
