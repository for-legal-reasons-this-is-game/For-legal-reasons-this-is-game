import { useQuery } from "@tanstack/react-query";
import { api } from "../api";
import "./Scoreboard.css";
import { Panel } from "../ui/Panel";

// The scoreboard of the newest 100 orders.
export function Scoreboard({ userId }: { userId: string }) {
    const q = useQuery({
        queryKey: ["users", userId, "orders", "record"],
        queryFn: () => api.users.orders(userId, { market: null, status: null, limit: 100, cursor: null }),
        refetchInterval: 5000,
    });
    const items = q.data?.items ?? [];
    if (items.length === 0) return null;

    const count = (test: (status: string | null, submission: string) => boolean) =>
        items.filter((o) => test(o.status, o.submission)).length;
    const scores = [
        { label: "Paid out", n: count((s) => s === "filled"), tone: "up" },
        { label: "Still riding", n: count((s) => s === "new" || s === "partially_filled" || s === "pending_trigger"), tone: "riding" },
        { label: "Walked away", n: count((s) => s === "cancelled" || s === "expired"), tone: "" },
        { label: "Refused", n: count((_, sub) => sub === "rejected"), tone: "down" },
    ];
    return (
        <Panel as="section" board className="record" aria-label="Your record">
            <h2>
                Your record
                <span>{q.data?.next_cursor ? "last 100 orders" : `${items.length} ${items.length === 1 ? "order" : "orders"}`}</span>
            </h2>
            <dl>
                {scores.map((s) => (
                    <div key={s.label} className={s.tone}>
                        <dd>{s.n}</dd>
                        <dt>{s.label}</dt>
                    </div>
                ))}
            </dl>
        </Panel>
    );
}
