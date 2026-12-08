import { useEffect, useMemo, useRef, useState } from "react";
import { useMutation, useQueries, useQueryClient } from "@tanstack/react-query";
import { uuidv7 } from "uuidv7";
import { api, errorMessage } from "../api";
import type { Market } from "../types/Market";
import type { Me } from "../types/Me";
import type { Order } from "../types/Order";
import type { OrderPayload } from "../types/OrderPayload";
import type { OrderType } from "../types/OrderType";
import type { Side } from "../types/Side";
import type { TimeInForce } from "../types/TimeInForce";
import type { TriggerDirection } from "../types/TriggerDirection";
import { useWalletAccounts } from "../lib/accounts";
import { money, trimDecimals, words } from "../lib/format";
import "./Ticket.css";

const TYPES: { id: OrderType; label: string }[] = [
    { id: "market", label: "Market" },
    { id: "limit", label: "Limit" },
    { id: "stop_limit", label: "Stop-limit" },
    { id: "stop_market", label: "Stop-market" },
];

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
    const [type, setType] = useState<OrderType>("market");
    const [amount, setAmount] = useState("");
    const [limit, setLimit] = useState("");
    const [trigger, setTrigger] = useState("");
    const [triggerDir, setTriggerDir] = useState<TriggerDirection>("last_at_or_above");
    const [protection, setProtection] = useState("");
    const [tif, setTif] = useState<TimeInForce>("gtc");
    const [expire, setExpire] = useState("");
    const [advanced, setAdvanced] = useState(false);
    const [done, setDone] = useState<Order | null>(null);
    const [problem, setProblem] = useState<string | null>(null);

    // One key per attempt: a retry after a network error sends the same key, so the order
    // can't be placed twice. A fresh key is made after the order goes through.
    const keyRef = useRef(uuidv7());

    const isLimit = type === "limit" || type === "stop_limit";
    const isStop = type === "stop_limit" || type === "stop_market";
    const quoteSized = side === "buy" && (type === "market" || type === "stop_market");
    const sizeSymbol = quoteSized ? market.quote_asset.symbol : market.base_asset.symbol;

    const estimate = useMemo(() => {
        const a = Number(amount);
        if (!Number.isFinite(a) || a <= 0) return null;
        if (quoteSized) {
            const p = Number(lastPrice);
            return p > 0 ? { text: `about ${trimDecimals((a / p).toFixed(8), 8)} ${market.base_asset.symbol}` } : null;
        }
        const p = Number(isLimit ? limit : lastPrice);
        return p > 0 ? { text: `about ${money((a * p).toFixed(market.quote_asset.decimals), 2)} ${market.quote_asset.symbol}` } : null;
    }, [amount, limit, lastPrice, quoteSized, isLimit, market]);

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
            order_type: type,
            time_in_force: tif,
            base_quantity: quoteSized ? null : need(amount),
            quote_quantity: quoteSized ? need(amount) : null,
            limit_price: isLimit ? need(limit) : null,
            trigger_price: isStop ? need(trigger) : null,
            trigger_direction: isStop ? triggerDir : null,
            protection_price: type === "stop_market" ? need(protection) : type === "market" ? need(protection) : null,
            expire_time: tif === "gtd" && expire ? new Date(expire).toISOString() : null,
        };
        place.mutate(payload);
    }

    const ready =
        amount.trim() !== "" &&
        (!isLimit || limit.trim() !== "") &&
        (!isStop || trigger.trim() !== "") &&
        (tif !== "gtd" || expire !== "");

    const feeBps = market.taker_fee_bps;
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

            <div className="ticket-types" role="group" aria-label="Order type">
                {TYPES.filter((t) => advanced || t.id === "market" || t.id === "limit").map((t) => (
                    <button key={t.id} type="button" aria-pressed={type === t.id} className={type === t.id ? "on" : ""} onClick={() => setType(t.id)}>
                        {t.label}
                    </button>
                ))}
            </div>

            {!closed && !missing && (
                <label className="field">
                    <span>{quoteSized ? "Spend" : "Amount"}</span>
                    <span className="input-wrap">
                        <input className="input" inputMode="decimal" autoComplete="off" placeholder="0.00" value={amount} onChange={(e) => setAmount(e.target.value)} />
                        <span className="suffix">{sizeSymbol}</span>
                    </span>
                </label>
            )}
            {!closed && !missing && isLimit && (
                <label className="field">
                    <span>Limit price</span>
                    <span className="input-wrap">
                        <input className="input" inputMode="decimal" autoComplete="off" placeholder={lastPrice ?? "0.00"} value={limit} onChange={(e) => setLimit(e.target.value)} />
                        <span className="suffix">{market.quote_asset.symbol}</span>
                    </span>
                </label>
            )}
            {!closed && !missing && isStop && (
                <div className="two">
                    <label className="field">
                        <span>Trigger price</span>
                        <input className="input" inputMode="decimal" autoComplete="off" value={trigger} onChange={(e) => setTrigger(e.target.value)} />
                    </label>
                    <label className="field">
                        <span>Triggers when price is</span>
                        <select className="input" value={triggerDir} onChange={(e) => setTriggerDir(e.target.value as TriggerDirection)}>
                            <option value="last_at_or_above">at or above</option>
                            <option value="last_at_or_below">at or below</option>
                        </select>
                    </label>
                </div>
            )}
            {!closed && !missing && (type === "market" || type === "stop_market") && advanced && (
                <label className="field">
                    <span>Worst price you’ll accept (optional)</span>
                    <input className="input" inputMode="decimal" autoComplete="off" value={protection} onChange={(e) => setProtection(e.target.value)} />
                </label>
            )}

            {!closed && !missing && (
                <>
                    <button type="button" className="btn btn-ghost adv" aria-expanded={advanced} onClick={() => setAdvanced(!advanced)}>
                        {advanced ? "Fewer options" : "More options"}
                    </button>
                    {advanced && (
                        <div className="two">
                            <label className="field">
                                <span>How long it stays</span>
                                <select className="input" value={tif} onChange={(e) => setTif(e.target.value as TimeInForce)}>
                                    <option value="gtc">Until cancelled</option>
                                    <option value="gtd">Until a date</option>
                                    <option value="ioc">Fill what it can now</option>
                                    <option value="fok">Fill all now or nothing</option>
                                </select>
                            </label>
                            {tif === "gtd" && (
                                <label className="field">
                                    <span>Expires</span>
                                    <input className="input" type="datetime-local" value={expire} onChange={(e) => setExpire(e.target.value)} />
                                </label>
                            )}
                        </div>
                    )}
                </>
            )}

            {estimate && <p className="dim num">{estimate.text}</p>}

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
                    {place.isPending ? "Placing…" : `${verb} ${market.base_asset.symbol}`}
                </button>
            </div>

            <p className="hold" aria-hidden="true">
                Price held for 0:{String(hold).padStart(2, "0")}
            </p>

            {done && (
                <div className={`msg ${done.submission === "rejected" ? "msg-error" : "msg-ok"}`} role="status">
                    {SUBMISSION_NOTE[done.submission]}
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
                Fee: {(feeBps / 100).toFixed(2)}%* on fills that take from the book, {(market.maker_fee_bps / 100).toFixed(2)}% on fills that
                rest in it. Minimum {market.min_base_quantity} {market.base_asset.symbol}. The countdown above is decorative.
            </p>
        </form>
    );
}
