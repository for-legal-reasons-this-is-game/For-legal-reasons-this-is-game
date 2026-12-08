import { Fragment, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api } from "../api";
import type { Ledger } from "../types/Ledger";
import type { Market } from "../types/Market";
import type { MarketStatus } from "../types/MarketStatus";
import type { MarketUpdatePayload } from "../types/MarketUpdatePayload";
import { useLedgers } from "../lib/accounts";
import { Empty, ErrorNote } from "../components/Note";
import { PlayerFunds } from "../components/PlayerFunds";
import { DailyPrizes } from "../components/DailyPrizes";
import "./Admin.css";

const STATUSES: { id: MarketStatus; label: string }[] = [
    { id: "trading", label: "Trading" },
    { id: "cancel_only", label: "Cancel only" },
    { id: "halted", label: "Halted" },
];

function CreateLedger() {
    const qc = useQueryClient();
    const [symbol, setSymbol] = useState("");
    const [name, setName] = useState("");
    const [decimals, setDecimals] = useState("2");
    const create = useMutation({
        mutationFn: () => api.ledgers.create({ symbol: symbol.trim(), name: name.trim(), decimals: Number(decimals) }),
        onSuccess: () => {
            setSymbol("");
            setName("");
            void qc.invalidateQueries({ queryKey: ["ledgers"] });
        },
    });
    const valid = symbol.trim() !== "" && name.trim() !== "" && Number.isInteger(Number(decimals)) && Number(decimals) >= 0;
    return (
        <form
            className="panel adm-form"
            onSubmit={(e) => {
                e.preventDefault();
                create.mutate();
            }}>
            <h2>Add an asset</h2>
            <p className="dim">An asset (ledger) is something that can be held and traded, like BTC or USD.</p>
            <div className="adm-row">
                <label className="field">
                    <span>Symbol</span>
                    <input className="input" value={symbol} onChange={(e) => setSymbol(e.target.value)} placeholder="BTC" />
                </label>
                <label className="field">
                    <span>Name</span>
                    <input className="input" value={name} onChange={(e) => setName(e.target.value)} placeholder="Bitcoin" />
                </label>
                <label className="field">
                    <span>Decimals</span>
                    <input className="input" inputMode="numeric" value={decimals} onChange={(e) => setDecimals(e.target.value)} />
                </label>
            </div>
            <button className="btn btn-go" disabled={!valid || create.isPending}>
                {create.isPending ? "Adding…" : "Add asset"}
            </button>
            {create.isSuccess && <div className="msg msg-ok">Added {create.data.symbol}.</div>}
            {create.isError && <ErrorNote error={create.error} overrides={{ 409: "An asset with that symbol already exists.", 400: "Check the symbol, name and decimals." }} />}
        </form>
    );
}

function LedgerRow({ ledger }: { ledger: Ledger }) {
    const qc = useQueryClient();
    const toggle = useMutation({
        mutationFn: () => api.ledgers.setEnabled(ledger.symbol, { enabled: !ledger.enabled }),
        onSuccess: () => void qc.invalidateQueries({ queryKey: ["ledgers"] }),
    });
    return (
        <tr>
            <td>
                <strong>{ledger.symbol}</strong>
            </td>
            <td data-label="Name">{ledger.name}</td>
            <td data-label="Decimals" className="r">{ledger.decimals}</td>
            <td data-label="Status">
                <span className={`chip ${ledger.enabled ? "up" : "down"}`}>{ledger.enabled ? "Enabled" : "Disabled"}</span>
            </td>
            <td className="r wide">
                <button className="btn" disabled={toggle.isPending} onClick={() => toggle.mutate()}>
                    {ledger.enabled ? "Disable" : "Enable"}
                </button>
                {toggle.isError && <span className="down"> failed</span>}
            </td>
        </tr>
    );
}

function CreateMarket({ ledgers }: { ledgers: Ledger[] }) {
    const qc = useQueryClient();
    const enabled = ledgers.filter((l) => l.enabled);
    const [base, setBase] = useState("");
    const [quote, setQuote] = useState("");
    const [priceDecimals, setPriceDecimals] = useState("2");
    const [minBase, setMinBase] = useState("");
    const [minQuote, setMinQuote] = useState("");
    const [qStep, setQStep] = useState("");
    const [pStep, setPStep] = useState("");

    const b = base || enabled[0]?.symbol || "";
    const q = quote || enabled.find((l) => l.symbol !== b)?.symbol || "";
    const symbol = b && q ? `${b}-${q}` : "";

    const create = useMutation({
        mutationFn: () =>
            api.markets.create({
                symbol,
                base_ledger_symbol: b,
                quote_ledger_symbol: q,
                price_decimals: Number(priceDecimals),
                min_base_quantity: minBase.trim(),
                min_quote_quantity: minQuote.trim(),
                quantity_step: qStep.trim() === "" ? null : qStep.trim(),
                price_step: pStep.trim() === "" ? null : pStep.trim(),
                // the engine charges no fees yet, but the API requires both rates
                maker_fee_bps: 0,
                taker_fee_bps: 0,
            }),
        onSuccess: () => {
            void qc.invalidateQueries({ queryKey: ["markets"] });
        },
    });

    const valid =
        b !== "" && q !== "" && b !== q && minBase.trim() !== "" && minQuote.trim() !== "" && priceDecimals.trim() !== "" && Number.isInteger(Number(priceDecimals));

    return (
        <form
            className="panel adm-form"
            onSubmit={(e) => {
                e.preventDefault();
                create.mutate();
            }}>
            <h2>Open a market</h2>
            <p className="dim">
                New markets start halted and switch to trading once the engine confirms them.
            </p>
            <div className="adm-row">
                <label className="field">
                    <span>Base asset (what is bought)</span>
                    <select className="input" value={b} onChange={(e) => setBase(e.target.value)}>
                        {enabled.map((l) => (
                            <option key={l.symbol} value={l.symbol}>
                                {l.symbol}
                            </option>
                        ))}
                    </select>
                </label>
                <label className="field">
                    <span>Quote asset (what it is priced in)</span>
                    <select className="input" value={q} onChange={(e) => setQuote(e.target.value)}>
                        {enabled.map((l) => (
                            <option key={l.symbol} value={l.symbol}>
                                {l.symbol}
                            </option>
                        ))}
                    </select>
                </label>
                <label className="field">
                    <span>Price decimals</span>
                    <input className="input" inputMode="numeric" value={priceDecimals} onChange={(e) => setPriceDecimals(e.target.value)} />
                </label>
            </div>
            <div className="adm-row">
                <label className="field">
                    <span>Minimum size ({b || "base"})</span>
                    <input className="input" inputMode="decimal" value={minBase} onChange={(e) => setMinBase(e.target.value)} placeholder="0.0001" />
                </label>
                <label className="field">
                    <span>Minimum value ({q || "quote"})</span>
                    <input className="input" inputMode="decimal" value={minQuote} onChange={(e) => setMinQuote(e.target.value)} placeholder="1" />
                </label>
                <label className="field">
                    <span>Size step (optional)</span>
                    <input className="input" inputMode="decimal" value={qStep} onChange={(e) => setQStep(e.target.value)} />
                </label>
                <label className="field">
                    <span>Price step (optional)</span>
                    <input className="input" inputMode="decimal" value={pStep} onChange={(e) => setPStep(e.target.value)} />
                </label>
            </div>
            <button className="btn btn-go" disabled={!valid || create.isPending}>
                {create.isPending ? "Opening…" : `Open ${symbol || "market"}`}
            </button>
            {create.isSuccess && <div className="msg msg-ok">Opened {create.data.symbol}. It will start trading shortly.</div>}
            {create.isError && (
                <ErrorNote
                    error={create.error}
                    overrides={{
                        400: "The market was refused. Check that the assets differ and are enabled, the price decimals fit them, and the minimums and steps use valid decimals.",
                        404: "One of those assets doesn’t exist.",
                        409: "A market with that symbol already exists.",
                    }}
                />
            )}
        </form>
    );
}

function MarketRow({ market }: { market: Market }) {
    const qc = useQueryClient();
    const [open, setOpen] = useState(false);
    const [minBase, setMinBase] = useState(market.min_base_quantity);
    const [minQuote, setMinQuote] = useState(market.min_quote_quantity);
    const [qStep, setQStep] = useState(market.quantity_step);
    const [pStep, setPStep] = useState(market.price_step);

    const patch = useMutation({
        mutationFn: (p: MarketUpdatePayload) => api.markets.update(market.symbol, p),
        onSuccess: () => void qc.invalidateQueries({ queryKey: ["markets"] }),
    });
    const none: MarketUpdatePayload = {
        status: null,
        min_base_quantity: null,
        min_quote_quantity: null,
        quantity_step: null,
        price_step: null,
        maker_fee_bps: null,
        taker_fee_bps: null,
    };

    // Only fields that differ from what the market has now are sent.
    function save(e: React.FormEvent) {
        e.preventDefault();
        const p: MarketUpdatePayload = { ...none };
        if (minBase.trim() !== market.min_base_quantity) p.min_base_quantity = minBase.trim();
        if (minQuote.trim() !== market.min_quote_quantity) p.min_quote_quantity = minQuote.trim();
        if (qStep.trim() !== market.quantity_step) p.quantity_step = qStep.trim();
        if (pStep.trim() !== market.price_step) p.price_step = pStep.trim();
        if (Object.values(p).every((v) => v === null)) return;
        patch.mutate(p);
    }

    return (
        <>
            <tr>
                <td>
                    <a href={`#/markets/${encodeURIComponent(market.symbol)}`}>
                        <strong>{market.symbol}</strong>
                    </a>
                </td>
                <td className="wide">
                    <select
                        className="input adm-select"
                        aria-label={`Status of ${market.symbol}`}
                        value={market.status}
                        disabled={patch.isPending}
                        onChange={(e) => patch.mutate({ ...none, status: e.target.value as MarketStatus })}>
                        {STATUSES.map((s) => (
                            <option key={s.id} value={s.id}>
                                {s.label}
                            </option>
                        ))}
                    </select>
                </td>
                <td className="r wide">
                    <button className="btn btn-ghost" aria-expanded={open} onClick={() => setOpen(!open)}>
                        {open ? "Close" : "Edit limits"}
                    </button>
                </td>
            </tr>
            {open && (
                <tr>
                    <td className="wide" colSpan={3}>
                        <form className="adm-form adm-edit" onSubmit={save}>
                            <div className="adm-row">
                                <label className="field">
                                    <span>Minimum size</span>
                                    <input className="input" value={minBase} onChange={(e) => setMinBase(e.target.value)} />
                                </label>
                                <label className="field">
                                    <span>Minimum value</span>
                                    <input className="input" value={minQuote} onChange={(e) => setMinQuote(e.target.value)} />
                                </label>
                                <label className="field">
                                    <span>Size step</span>
                                    <input className="input" value={qStep} onChange={(e) => setQStep(e.target.value)} />
                                </label>
                                <label className="field">
                                    <span>Price step</span>
                                    <input className="input" value={pStep} onChange={(e) => setPStep(e.target.value)} />
                                </label>
                            </div>
                            <button className="btn btn-go" disabled={patch.isPending}>
                                {patch.isPending ? "Saving…" : "Save changes"}
                            </button>
                            {patch.isSuccess && <span className="msg msg-ok">Saved.</span>}
                        </form>
                    </td>
                </tr>
            )}
            {patch.isError && (
                <tr>
                    <td className="wide" colSpan={3}>
                        <ErrorNote error={patch.error} overrides={{ 400: "That change was refused. Check the values.", 404: "This market no longer exists." }} />
                    </td>
                </tr>
            )}
        </>
    );
}

function Users() {
    const q = useQuery({ queryKey: ["users"], queryFn: api.users.list });
    const [openId, setOpenId] = useState<string | null>(null);
    const [find, setFind] = useState("");
    if (q.isError) return <ErrorNote error={q.error} />;
    if (!q.data) return <p className="dim">Loading players…</p>;
    if (q.data.length === 0) return <Empty title="No players yet">Players appear after their first login.</Empty>;
    const shown = q.data.filter((u) => u.user_name.toLowerCase().includes(find.trim().toLowerCase()));
    return (
        <div className="panel scroll adm-players">
            <input className="input" type="search" aria-label="Find a player" placeholder="Find a player by name" value={find} onChange={(e) => setFind(e.target.value)} />
            {shown.length === 0 && <p className="dim">No player by that name.</p>}
            <table className="table rows">
                <thead>
                    <tr>
                        <th>Name</th>
                        <th>User ID</th>
                        <th>
                            <span className="sr">Actions</span>
                        </th>
                    </tr>
                </thead>
                <tbody>
                    {shown.map((u) => {
                        const open = openId === u.user_id;
                        return (
                            <Fragment key={u.user_id}>
                                <tr>
                                    <td>
                                        <strong>{u.user_name}</strong>
                                    </td>
                                    <td className="dim num wide">{u.user_id}</td>
                                    <td className="r wide">
                                        <button className="btn btn-ghost" aria-expanded={open} onClick={() => setOpenId(open ? null : u.user_id)}>
                                            {open ? "Close" : "Add funds"}
                                        </button>
                                    </td>
                                </tr>
                                {open && (
                                    <tr>
                                        <td className="wide" colSpan={3}>
                                            <PlayerFunds userId={u.user_id} name={u.user_name} />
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

export function Admin() {
    const ledgers = useLedgers();
    const markets = useQuery({ queryKey: ["markets"], queryFn: api.markets.list });
    return (
        <div className="stack">
            <h1 className="sec-title">The house</h1>

            <section className="adm-section" aria-labelledby="adm-u">
                <h2 id="adm-u" className="adm-h">
                    Players
                </h2>
                <Users />
            </section>

            <section className="adm-section" aria-labelledby="adm-d">
                <h2 id="adm-d" className="adm-h">
                    Daily reward
                </h2>
                {ledgers.data && <DailyPrizes ledgers={ledgers.data} />}
            </section>

            <section className="adm-section" aria-labelledby="adm-m">
                <h2 id="adm-m" className="adm-h">
                    Markets
                </h2>
                {markets.isError && <ErrorNote error={markets.error} />}
                {markets.isSuccess && markets.data.length === 0 && <Empty title="No markets yet">Add two assets, then open the first market below.</Empty>}
                {markets.data && markets.data.length > 0 && (
                    <div className="panel scroll">
                        <table className="table rows">
                            <thead>
                                <tr>
                                    <th>Market</th>
                                    <th>Status</th>
                                    <th>
                                        <span className="sr">Actions</span>
                                    </th>
                                </tr>
                            </thead>
                            <tbody>
                                {markets.data.map((m) => (
                                    <MarketRow key={`${m.symbol}-${m.status}-${m.min_base_quantity}-${m.min_quote_quantity}-${m.quantity_step}-${m.price_step}`} market={m} />
                                ))}
                            </tbody>
                        </table>
                    </div>
                )}
                {ledgers.data && <CreateMarket ledgers={ledgers.data} />}
            </section>

            <section className="adm-section" aria-labelledby="adm-l">
                <h2 id="adm-l" className="adm-h">
                    Assets
                </h2>
                {ledgers.isError && <ErrorNote error={ledgers.error} />}
                {ledgers.data && ledgers.data.length > 0 && (
                    <div className="panel scroll">
                        <table className="table rows">
                            <thead>
                                <tr>
                                    <th>Symbol</th>
                                    <th>Name</th>
                                    <th className="r">Decimals</th>
                                    <th>Status</th>
                                    <th>
                                        <span className="sr">Actions</span>
                                    </th>
                                </tr>
                            </thead>
                            <tbody>
                                {ledgers.data.map((l) => (
                                    <LedgerRow key={`${l.symbol}-${l.enabled}`} ledger={l} />
                                ))}
                            </tbody>
                        </table>
                    </div>
                )}
                <CreateLedger />
            </section>
        </div>
    );
}
