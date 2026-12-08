import { Fragment, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, errorMessage } from "../api";
import type { Order } from "../types/Order";
import { dateTimeOf, shortId, timeOf, words } from "../lib/format";
import { ErrorNote } from "./Note";
import { go, marketPath } from "../lib/router";
import { Button } from "../ui/Button";
import { Icon } from "../ui/Icon";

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
        mutationFn: () => api.orders.cancel(order.user_id, order.order_id),
        onSuccess: () => {
            // The engine confirms later; look again a couple of times.
            for (const ms of [500, 1500, 3500])
                setTimeout(() => void qc.invalidateQueries({ queryKey: ["users", userId, "orders"] }), ms);
            setAsking(false);
        },
    });
    if (!cancellable(order)) return null;
    // the house sees everyone's orders, but only their owner can cancel them
    if (order.user_id !== userId) return <span className="dim">Another player’s</span>;
    if (cancel.isError)
        return (
            <span className="down" role="alert">
                {errorMessage(cancel.error)}
            </span>
        );
    if (cancel.isSuccess) return <span className="dim">Cancelling…</span>;
    if (!asking)
        return (
            <Button className="text-[0.8rem]" variant="ghost" onClick={() => setAsking(true)}>
                Cancel
            </Button>
        );
    return (
        <span className="inline-flex flex-wrap items-center gap-[0.5rem]">
            <span className="fine">The price may move without you.</span>
            <Button className="px-[0.8rem] py-[0.25rem]" variant="go" onClick={() => setAsking(false)}>
                Keep it
            </Button>
            <Button className="text-[0.8rem]" variant="ghost" disabled={cancel.isPending} onClick={() => cancel.mutate()}>
                {cancel.isPending ? "Cancelling…" : "Cancel anyway"}
            </Button>
        </span>
    );
}

function Fills({ orderId }: { orderId: string }) {
    const q = useQuery({ queryKey: ["orders", orderId, "trades"], queryFn: () => api.orders.trades(orderId) });
    if (q.isError) return <ErrorNote error={q.error} />;
    if (!q.data) return <p className="dim">Loading fills…</p>;
    if (q.data.length === 0) return <p className="dim">No fills yet.</p>;
    return (
        <table className="table">
            <thead>
                <tr>
                    <th>Time</th>
                    <th className="r">Price</th>
                    <th className="r">Size</th>
                    <th className="r">Value</th>
                </tr>
            </thead>
            <tbody>
                {q.data.map((t) => (
                    <tr key={t.trade_id}>
                        <td className="dim">{timeOf(t.engine_time)}</td>
                        <td className="r">{t.price}</td>
                        <td className="r">{t.base_quantity}</td>
                        <td className="r">{t.quote_quantity}</td>
                    </tr>
                ))}
            </tbody>
        </table>
    );
}

export function OrdersTable({ orders, userId, showMarket }: { orders: Order[]; userId: string; showMarket: boolean }) {
    const [expanded, setExpanded] = useState<string | null>(null);
    const cols = showMarket ? 9 : 8;
    return (
        <div className="scroll">
            <table className="table rows">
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
                            <Fragment key={o.order_id}>
                            <tr title={`Order ${shortId(o.order_id)}`}>
                                <td className="dim wide">
                                    <Button className="p-0 text-[length:inherit] no-underline"
                                        variant="ghost"
                                        aria-expanded={expanded === o.order_id}
                                        aria-label="Show fills"
                                        onClick={() => setExpanded(expanded === o.order_id ? null : o.order_id)}>
                                        <Icon className="chevron" name={expanded === o.order_id ? "chevron-down" : "chevron-right"} />
                                        {dateTimeOf(o.created_at)}
                                    </Button>
                                </td>
                                {showMarket && (
                                    <td data-label="Market">
                                        <a href={`#${marketPath(o.market)}`} onClick={(e) => { e.preventDefault(); go(marketPath(o.market)); }}>
                                            {o.market}
                                        </a>
                                    </td>
                                )}
                                <td data-label="Side" className={o.side === "buy" ? "up" : "down"}>{o.side}</td>
                                <td data-label="Type">{words(o.order_type)}</td>
                                <td data-label="Size" className="r">{size}</td>
                                <td data-label="Price" className="r">{o.limit_price ?? o.trigger_price ?? "market"}</td>
                                <td data-label="Filled" className="r">{o.filled_base_quantity}</td>
                                <td data-label="Status">
                                    <span className={`stamp ${st.tone}`}>{st.label}</span>
                                    {o.reject_reason && <span className="fine"> {words(o.reject_reason)}</span>}
                                </td>
                                <td className="r wide">
                                    <CancelCell order={o} userId={userId} />
                                </td>
                            </tr>
                            {expanded === o.order_id && (
                                <tr>
                                    <td className="wide" colSpan={cols}>
                                        <Fills orderId={o.order_id} />
                                    </td>
                                </tr>
                            )}
                            </Fragment>
                        );
                    })}
                </tbody>
            </table>
        </div>
    );
}
