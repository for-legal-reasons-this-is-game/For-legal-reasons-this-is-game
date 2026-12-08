import { useEffect, useMemo, useRef, useState } from "react";
import { useMutation, useQueries, useQuery, useQueryClient } from "@tanstack/react-query";
import { uuidv7 } from "uuidv7";
import { api, errorMessage } from "../api";
import type { Market } from "../types/Market";
import type { Me } from "../types/Me";
import type { Order } from "../types/Order";
import type { OrderPayload } from "../types/OrderPayload";
import type { Side } from "../types/Side";
import { useWalletAccounts } from "../lib/accounts";
import { money, words } from "../lib/format";
import "./Ticket.css";

// The price "hold" below is decoration: it resets by itself and changes nothing about the order.
function useHold(seconds: number) {
    const [left, setLeft] = useState(seconds);
    useEffect(() => {
        const id = window.setInterval(() => setLeft((s) => (s <= 1 ? seconds : s - 1)), 1000);
        return () => window.clearInterval(id);
    }, [seconds]);
    return left;
}

const SUBMISSION_NOTE: Record<Order["submission"], string> = {
    reserving: "Order saved. Reserving your funds.",
    sent: "Order sent to the table.",
    accepted: "Order accepted.",
    rejected: "Order rejected.",
};

export function Ticket({ market, me, lastPrice }: { market: Market; me: Me; lastPrice: string | null }) {
    const qc = useQueryClient();
    const hold = useHold(15);
    const { accounts, isPending: accountsPending } = useWalletAccounts(me.user_id);

    const base = accounts.find((a) => a.symbol === market.base_asset.symbol && a.account_status === "active");
    const quote = accounts.find((a) => a.symbol === market.quote_asset.symbol && a.account_status === "active");

    const positions = useQueries({
        queries: [base, quote].map((a) => ({
            queryKey: ["accounts", a?.account_id ?? "none", "position"],
            queryFn: () => api.accounts.position(a!.account_id),
            enabled: !!a,
            refetchInterval: 8000,
        })),
    });
    const baseBal = positions[0].data?.net_posted;
    const quoteBal = positions[1].data?.net_posted;

    const [side, setSide] = useState<Side>("buy");
    const [amount, setAmount] = useState("");
    // null until the player types: the field then holds the market price and follows it.
    const [typedLimit, setLimit] = useState<string | null>(null);
    const limit = typedLimit ?? lastPrice ?? "";
    const [done, setDone] = useState<Order | null>(null);
    const [problem, setProblem] = useState<string | null>(null);

    // One key per attempt: a retry after a network error sends the same key, so the order
    // can't be placed twice. A fresh key is made after the order goes through.
    const keyRef = useRef(uuidv7());

    // The engine only runs limit orders that stay until cancelled, so that is all the slip offers.
    const estimate = useMemo(() => {
        const total = Number(amount) * Number(limit);
        if (!Number.isFinite(total) || total <= 0) return null;
        return `about ${money(total.toFixed(market.quote_asset.decimals), 2)} ${market.quote_asset.symbol}`;
    }, [amount, limit, market]);

    const place = useMutation({
        mutationFn: (payload: OrderPayload) => api.orders.create(me.user_id, payload),
        onSuccess: (order) => {
            setDone(order);
            setProblem(null);
            setAmount("");
            keyRef.current = uuidv7();
            void qc.invalidateQueries({ queryKey: ["users", me.user_id, "orders"] });
            void qc.invalidateQueries({ queryKey: ["markets", market.symbol] });
            void qc.invalidateQueries({ queryKey: ["accounts"] });
        },
        onError: (e) => {
            setDone(null);
            // A 4xx is a final answer, and a refused order keeps its key: the next try needs a new one.
            // After a network or server error the key stays, so the order can't be placed twice.
            if (e.kind === "http" && e.status < 500) keyRef.current = uuidv7();
            setProblem(
                errorMessage(e, {
                    400: `The order was refused. Check the size against the minimum (${market.min_base_quantity} ${market.base_asset.symbol}), the step (${market.quantity_step}) and the price step (${market.price_step}).`,
                    403: "This order isn’t allowed for this account.",
                    404: "This market or account no longer exists.",
                    409: "The order was refused. Check that you have enough funds and that the account and market are open.",
                    422: "Some of the fields are missing or malformed.",
                }),
            );
        },
    });

    // the reply comes before the engine's verdict, so look at the order until it has one
    const verdict = useQuery({
        queryKey: ["orders", done?.order_id],
        queryFn: () => api.orders.get(done!.order_id),
        enabled: !!done && done.submission !== "rejected",
        refetchInterval: (q) => (q.state.data?.status ? false : 1500),
    });

    const closed = market.status !== "trading";
    const missing = !base || !quote;

    function submit(e: React.FormEvent) {
        e.preventDefault();
        if (!base || !quote) return;
        setDone(null);
        setProblem(null);
        const need = (v: string) => (v.trim() === "" ? null : v.trim());
        const payload: OrderPayload = {
            idempotency_key: keyRef.current,
            market: market.symbol,
            base_account_id: base.account_id,
            quote_account_id: quote.account_id,
            side,
            order_type: "limit",
            time_in_force: "gtc",
            base_quantity: need(amount),
            quote_quantity: null,
            limit_price: need(limit),
            trigger_price: null,
            trigger_direction: null,
            protection_price: null,
            expire_time: null,
        };
        place.mutate(payload);
    }

    const ready = amount.trim() !== "" && limit.trim() !== "";

    const verb = side === "buy" ? "Buy" : "Sell";

    return (
        <form className="panel ticket" onSubmit={submit} aria-label={`Trade ${market.symbol}`}>
            <div className="ticket-head">
                <h2>Bet slip</h2>
                <span>{market.symbol}</span>
            </div>
            <div className="ticket-side" role="group" aria-label="Side">
                <button type="button" className={`side-buy ${side === "buy" ? "on" : ""}`} aria-pressed={side === "buy"} onClick={() => setSide("buy")}>
                    Buy
                </button>
                <button type="button" className={`side-sell ${side === "sell" ? "on" : ""}`} aria-pressed={side === "sell"} onClick={() => setSide("sell")}>
                    sell
                </button>
            </div>

            {!closed && !missing && (
                <label className="field">
                    <span>Amount</span>
                    <span className="input-wrap">
                        <input className="input" inputMode="decimal" autoComplete="off" placeholder="0.00" value={amount} onChange={(e) => setAmount(e.target.value)} />
                        <span className="suffix">{market.base_asset.symbol}</span>
                    </span>
                </label>
            )}
            {!closed && !missing && (
                <label className="field">
                    <span>Limit price</span>
                    <span className="input-wrap">
                        <input className="input" inputMode="decimal" autoComplete="off" placeholder="0.00" value={limit} onChange={(e) => setLimit(e.target.value)} />
                        <span className="suffix">{market.quote_asset.symbol}</span>
                    </span>
                </label>
            )}
            {estimate && <p className="dim num">{estimate}</p>}

            {accountsPending ? (
                <p className="dim">Counting your chips…</p>
            ) : missing ? (
                <div className="msg msg-ok">
                    You need a {market.base_asset.symbol} account and a {market.quote_asset.symbol} account to sit at this table.{" "}
                    <a href="#/wallet">Open them in your wallet</a>.
                </div>
            ) : (
                <p className="fine">
                    In your wallet: {money(quoteBal, market.quote_asset.decimals > 4 ? 4 : market.quote_asset.decimals)} {market.quote_asset.symbol} ·{" "}
                    {money(baseBal, 4)} {market.base_asset.symbol}
                </p>
            )}

            {closed && (
                <div className="msg msg-error">
                    This table is {market.status === "halted" ? "halted" : "closed to new orders"}. You can only cancel what is already there.
                </div>
            )}

            <div className="cta-wrap">
                <button
                    className={`btn ticket-go ${side === "buy" ? "btn-go bulbs" : ""}`}
                    type="submit"
                    disabled={closed || missing || !ready || place.isPending}>
                    {place.isPending
                        ? "Placing…"
                        : !closed && !missing && !ready
                          ? `Enter ${amount.trim() === "" ? "an amount" : "a price"}`
                          : `${verb} ${market.base_asset.symbol}`}
                </button>
            </div>

            <p className="hold" aria-hidden="true">
                Price held for 0:{String(hold).padStart(2, "0")}
            </p>

            {done && (
                <div className={`msg ${done.submission === "rejected" ? "msg-error" : "msg-ok"}`} role="status">
                    {verdict.data?.cancel_reason === "self_trade"
                        ? "Stopped: this order would have traded with your own waiting order."
                        : SUBMISSION_NOTE[done.submission]}
                    {done.reject_reason ? ` Reason: ${words(done.reject_reason)}.` : ""}
                    {done.reject_detail ? ` ${done.reject_detail}` : ""}
                </div>
            )}
            {problem && (
                <div className="msg msg-error" role="alert">
                    {problem}
                </div>
            )}

            <p className="fine">
                Minimum {market.min_base_quantity} {market.base_asset.symbol}. Your order waits in the book until it fills or you cancel it. The
                countdown above is decorative.
            </p>
        </form>
    );
}
