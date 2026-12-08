import { useState } from "react";
import { keepPreviousData, useQuery } from "@tanstack/react-query";
import { api } from "../api";
import type { Me } from "../types/Me";
import type { OrderStatusFilter } from "../types/OrderStatusFilter";
import { OrdersTable } from "../components/OrdersTable";
import { MyTrades } from "../components/MyTrades";
import { Scoreboard } from "../components/Scoreboard";
import { Empty, ErrorNote } from "../components/Note";
import { words } from "../lib/format";

const FILTERS: (OrderStatusFilter | "all")[] = ["all", "open", "filled", "cancelled", "expired"];

export function Orders({ me }: { me: Me }) {
    const [status, setStatus] = useState<OrderStatusFilter | "all">("all");
    // cursors seen so far; the last one is the page on screen
    const [cursors, setCursors] = useState<(string | null)[]>([null]);
    const cursor = cursors[cursors.length - 1];

    const q = useQuery({
        queryKey: ["users", me.user_id, "orders", status, cursor],
        queryFn: () =>
            api.users.orders(me.user_id, { market: null, status: status === "all" ? null : status, limit: 25, cursor }),
        placeholderData: keepPreviousData,
        refetchInterval: 5000,
    });

    return (
        <div className="stack">
            <h1 className="sec-title">Your orders</h1>
            <Scoreboard userId={me.user_id} />
            <div role="group" aria-label="Filter by status" style={{ display: "flex", gap: "0.35rem", flexWrap: "wrap" }}>
                {FILTERS.map((f) => (
                    <button
                        key={f}
                        className={`btn ${f === status ? "btn-go" : ""}`}
                        aria-pressed={f === status}
                        onClick={() => {
                            setStatus(f);
                            setCursors([null]);
                        }}>
                        {f === "all" ? "All" : words(f)}
                    </button>
                ))}
            </div>
            <div className="panel">
                {q.isError && <ErrorNote error={q.error} />}
                {q.isSuccess && q.data.items.length === 0 && (
                    <Empty title="Nothing here yet">
                        Orders you place show up here. <a href="#/">Pick a market</a> and place one.
                    </Empty>
                )}
                {q.isSuccess && q.data.items.length > 0 && (
                    <OrdersTable orders={q.data.items} userId={me.user_id} showMarket />
                )}
                <div style={{ display: "flex", gap: "0.5rem", marginTop: "0.9rem" }}>
                    <button className="btn" disabled={cursors.length === 1} onClick={() => setCursors((c) => c.slice(0, -1))}>
                        Newer
                    </button>
                    <button
                        className="btn"
                        disabled={!q.data?.next_cursor || q.isPlaceholderData}
                        onClick={() => q.data?.next_cursor && setCursors((c) => [...c, q.data!.next_cursor])}>
                        Older
                    </button>
                </div>
            </div>
            <h2 className="sec-title">Your trades</h2>
            <div className="panel">
                <MyTrades userId={me.user_id} />
            </div>
        </div>
    );
}
