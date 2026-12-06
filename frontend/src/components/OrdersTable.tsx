import { useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { api, errorMessage } from "../api";
import type { Order } from "../types/Order";
import { dateTimeOf, shortId, words } from "../lib/format";
import { go, marketPath } from "../lib/router";

function statusOf(o: Order): { label: string; tone: "up" | "down" | "" } {
    if (o.submission === "rejected") return { label: "Rejected", tone: "down" };
    if (o.submission !== "accepted" || o.status === null)
        return { label: o.submission === "reserving" ? "Reserving funds" : "Sending", tone: "" };
    switch (o.status) {
        case "filled":
            return { label: "Filled", tone: "up" };
        case "cancelled":
        case "expired":
            return { label: words(o.status), tone: "down" };
        default:
            return { label: words(o.status), tone: "" };
    }
}

const cancellable = (o: Order) =>
    o.submission === "accepted" &&
    (o.status === "new" || o.status === "partially_filled" || o.status === "pending_trigger");

function CancelCell({ order, userId }: { order: Order; userId: string }) {
    const qc = useQueryClient();
    const [asking, setAsking] = useState(false);
    const cancel = useMutation({
        mutationFn: () => api.orders.cancel(userId, order.order_id),
        onSuccess: () => {
            // The engine confirms later; look again a couple of times.
            for (const ms of [500, 1500, 3500])
                setTimeout(() => void qc.invalidateQueries({ queryKey: ["users", userId, "orders"] }), ms);
            setAsking(false);
        },
    });
    if (!cancellable(order)) return null;
    if (cancel.isError)
        return (
            <span className="down" role="alert">
                {errorMessage(cancel.error)}
            </span>
        );
    if (cancel.isSuccess) return <span className="dim">Cancelling…</span>;
    if (!asking)
        return (
            <button className="btn btn-ghost" style={{ fontSize: "0.8rem" }} onClick={() => setAsking(true)}>
                Cancel
            </button>
        );
    return (
        <span style={{ display: "inline-flex", gap: "0.5rem", alignItems: "center", flexWrap: "wrap" }}>
            <span className="fine">The price may move without you.</span>
            <button className="btn btn-gold" style={{ padding: "0.25rem 0.8rem" }} onClick={() => setAsking(false)}>
                Keep it
            </button>
            <button className="btn btn-ghost" style={{ fontSize: "0.8rem" }} disabled={cancel.isPending} onClick={() => cancel.mutate()}>
                {cancel.isPending ? "Cancelling…" : "Cancel anyway"}
            </button>
        </span>
    );
}

export function OrdersTable({ orders, userId, showMarket }: { orders: Order[]; userId: string; showMarket: boolean }) {
    return (
        <div className="scroll">
            <table className="table">
                <thead>
                    <tr>
                        <th>Placed</th>
                        {showMarket && <th>Market</th>}
                        <th>Side</th>
                        <th>Type</th>
                        <th className="r">Size</th>
                        <th className="r">Price</th>
                        <th className="r">Filled</th>
                        <th>Status</th>
                        <th>
                            <span className="sr">Actions</span>
                        </th>
                    </tr>
                </thead>
                <tbody>
                    {orders.map((o) => {
                        const st = statusOf(o);
                        const size = o.base_quantity ?? (o.quote_quantity ? `${o.quote_quantity} (quote)` : "–");
                        return (
                            <tr key={o.order_id} title={`Order ${shortId(o.order_id)}`}>
                                <td className="dim">{dateTimeOf(o.created_at)}</td>
                                {showMarket && (
                                    <td>
                                        <a href={`#${marketPath(o.market)}`} onClick={(e) => { e.preventDefault(); go(marketPath(o.market)); }}>
                                            {o.market}
                                        </a>
                                    </td>
                                )}
                                <td className={o.side === "buy" ? "up" : "down"}>{o.side}</td>
                                <td>{words(o.order_type)}</td>
                                <td className="r">{size}</td>
                                <td className="r">{o.limit_price ?? o.trigger_price ?? "market"}</td>
                                <td className="r">{o.filled_base_quantity}</td>
                                <td>
                                    <span className={`chip ${st.tone}`}>{st.label}</span>
                                    {o.reject_reason && <span className="fine"> {words(o.reject_reason)}</span>}
                                </td>
                                <td className="r">
                                    <CancelCell order={o} userId={userId} />
                                </td>
                            </tr>
                        );
                    })}
                </tbody>
            </table>
        </div>
    );
}
