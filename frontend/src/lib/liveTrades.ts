import { useEffect, useMemo, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { api } from "../api";
import type { Side } from "../types/Side";

// What the table needs of a trade. The REST list and the WebSocket both have all of these.
export type PublicTrade = {
    trade_id: string;
    price: string;
    base_quantity: string;
    quote_quantity: string;
    taker_side: Side;
    engine_time: string;
};

const PAGES = 5;

function isTrade(x: unknown): x is PublicTrade & { type: "trade" } {
    if (typeof x !== "object" || x === null) return false;
    const o = x as Record<string, unknown>;
    return (
        o.type === "trade" &&
        typeof o.trade_id === "string" &&
        typeof o.price === "string" &&
        typeof o.engine_time === "string"
    );
}

// Recent trades of one market (a few REST pages) kept current by the market's WebSocket.
// "resync" from the server, or a reconnect, re-reads the REST pages.
export function useLiveTrades(symbol: string) {
    const qc = useQueryClient();
    const queryKey = ["markets", symbol, "trades", "recent"];
    const history = useQuery({
        queryKey,
        queryFn: async () => {
            const all: PublicTrade[] = [];
            let cursor: string | null = null;
            for (let i = 0; i < PAGES; i++) {
                const page = await api.markets.trades(symbol, { limit: null, cursor });
                all.push(...page.items);
                if (!page.next_cursor) break;
                cursor = page.next_cursor;
            }
            return all;
        },
    });

    const [live, setLive] = useState<PublicTrade[]>([]);
    const [connected, setConnected] = useState(false);

    useEffect(() => {
        let closed = false;
        let socket: WebSocket | null = null;
        let retry: ReturnType<typeof setTimeout> | undefined;
        let attempt = 0;
        const open = () => {
            const proto = window.location.protocol === "https:" ? "wss" : "ws";
            socket = new WebSocket(
                `${proto}://${window.location.host}/api/v1/markets/${encodeURIComponent(symbol)}/ws`,
            );
            socket.onopen = () => {
                attempt = 0;
                setConnected(true);
                void qc.invalidateQueries({ queryKey: ["markets", symbol, "trades", "recent"] });
                void qc.invalidateQueries({ queryKey: ["markets", symbol, "ticker"] });
            };
            socket.onmessage = (ev) => {
                let msg: unknown;
                try {
                    msg = JSON.parse(String(ev.data));
                } catch {
                    return;
                }
                if (isTrade(msg)) {
                    setLive((cur) => [msg, ...cur].slice(0, 500));
                    void qc.invalidateQueries({ queryKey: ["markets", symbol, "ticker"] });
                } else if (
                    typeof msg === "object" &&
                    msg !== null &&
                    (msg as { type?: unknown }).type === "resync"
                ) {
                    setLive([]);
                    void qc.invalidateQueries({ queryKey: ["markets", symbol, "trades", "recent"] });
                }
            };
            socket.onclose = () => {
                setConnected(false);
                if (closed) return;
                retry = setTimeout(open, Math.min(1000 * 2 ** attempt++, 15000));
            };
        };
        open();
        return () => {
            closed = true;
            clearTimeout(retry);
            socket?.close();
        };
    }, [symbol, qc]);

    const trades = useMemo(() => {
        const map = new Map<string, PublicTrade>();
        for (const t of history.data ?? []) map.set(t.trade_id, t);
        for (const t of live) map.set(t.trade_id, t);
        return [...map.values()].sort((a, b) =>
            a.engine_time < b.engine_time ? 1 : a.engine_time > b.engine_time ? -1 : 0,
        );
    }, [history.data, live]);

    return { trades, connected, isPending: history.isPending, error: history.error };
}
