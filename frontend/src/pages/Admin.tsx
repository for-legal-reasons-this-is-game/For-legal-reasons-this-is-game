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
import { Button } from "../ui/Button";
import { Chip } from "../ui/Chip";
import { Field } from "../ui/Field";
import { Input } from "../ui/Input";
import { Message } from "../ui/Message";
import { Panel } from "../ui/Panel";
import { Select } from "../ui/Select";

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
        <Panel
            as="form" className="adm-form"
            onSubmit={(e) => {
                e.preventDefault();
                create.mutate();
            }}>
            <h2>Add an asset</h2>
            <p className="dim">An asset (ledger) is something that can be held and traded, like BTC or USD.</p>
            <div className="adm-row">
                <Field label="Symbol">
                    <Input value={symbol} onChange={(e) => setSymbol(e.target.value)} placeholder="BTC" />
                </Field>
                <Field label="Name">
                    <Input value={name} onChange={(e) => setName(e.target.value)} placeholder="Bitcoin" />
                </Field>
                <Field label="Decimals">
                    <Input inputMode="numeric" value={decimals} onChange={(e) => setDecimals(e.target.value)} />
                </Field>
            </div>
            <Button variant="go" disabled={!valid || create.isPending}>
                {create.isPending ? "Adding…" : "Add asset"}
            </Button>
            {create.isSuccess && <Message tone="ok">Added {create.data.symbol}.</Message>}
            {create.isError && <ErrorNote error={create.error} overrides={{ 409: "An asset with that symbol already exists.", 400: "Check the symbol, name and decimals." }} />}
        </Panel>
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
                <Chip tone={ledger.enabled ? "up" : "down"}>{ledger.enabled ? "Enabled" : "Disabled"}</Chip>
            </td>
            <td className="r wide">
                <Button disabled={toggle.isPending} onClick={() => toggle.mutate()}>
                    {ledger.enabled ? "Disable" : "Enable"}
                </Button>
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
        <Panel
            as="form" className="adm-form"
            onSubmit={(e) => {
                e.preventDefault();
                create.mutate();
            }}>
            <h2>Open a market</h2>
            <p className="dim">
                New markets start halted and switch to trading once the engine confirms them.
            </p>
            <div className="adm-row">
                <Field label="Base asset (what is bought)">
                    <Select value={b} onChange={(e) => setBase(e.target.value)}>
                        {enabled.map((l) => (
                            <option key={l.symbol} value={l.symbol}>
                                {l.symbol}
                            </option>
                        ))}
                    </Select>
                </Field>
                <Field label="Quote asset (what it is priced in)">
                    <Select value={q} onChange={(e) => setQuote(e.target.value)}>
                        {enabled.map((l) => (
                            <option key={l.symbol} value={l.symbol}>
                                {l.symbol}
                            </option>
                        ))}
                    </Select>
                </Field>
                <Field label="Price decimals">
                    <Input inputMode="numeric" value={priceDecimals} onChange={(e) => setPriceDecimals(e.target.value)} />
                </Field>
            </div>
            <div className="adm-row">
                <Field label={<>Minimum size ({b || "base"})</>}>
                    <Input inputMode="decimal" value={minBase} onChange={(e) => setMinBase(e.target.value)} placeholder="0.0001" />
                </Field>
                <Field label={<>Minimum value ({q || "quote"})</>}>
                    <Input inputMode="decimal" value={minQuote} onChange={(e) => setMinQuote(e.target.value)} placeholder="1" />
                </Field>
                <Field label="Size step (optional)">
                    <Input inputMode="decimal" value={qStep} onChange={(e) => setQStep(e.target.value)} />
                </Field>
                <Field label="Price step (optional)">
                    <Input inputMode="decimal" value={pStep} onChange={(e) => setPStep(e.target.value)} />
                </Field>
            </div>
            <Button variant="go" disabled={!valid || create.isPending}>
                {create.isPending ? "Opening…" : `Open ${symbol || "market"}`}
            </Button>
            {create.isSuccess && <Message tone="ok">Opened {create.data.symbol}. It will start trading shortly.</Message>}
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
        </Panel>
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
                    <Select
                        className="adm-select"
                        aria-label={`Status of ${market.symbol}`}
                        value={market.status}
                        disabled={patch.isPending}
                        onChange={(e) => patch.mutate({ ...none, status: e.target.value as MarketStatus })}>
                        {STATUSES.map((s) => (
                            <option key={s.id} value={s.id}>
                                {s.label}
                            </option>
                        ))}
                    </Select>
                </td>
                <td className="r wide">
                    <Button variant="ghost" aria-expanded={open} onClick={() => setOpen(!open)}>
                        {open ? "Close" : "Edit limits"}
                    </Button>
                </td>
            </tr>
            {open && (
                <tr>
                    <td className="wide" colSpan={3}>
                        <form className="adm-form adm-edit" onSubmit={save}>
                            <div className="adm-row">
                                <Field label="Minimum size">
                                    <Input value={minBase} onChange={(e) => setMinBase(e.target.value)} />
                                </Field>
                                <Field label="Minimum value">
                                    <Input value={minQuote} onChange={(e) => setMinQuote(e.target.value)} />
                                </Field>
                                <Field label="Size step">
                                    <Input value={qStep} onChange={(e) => setQStep(e.target.value)} />
                                </Field>
                                <Field label="Price step">
                                    <Input value={pStep} onChange={(e) => setPStep(e.target.value)} />
                                </Field>
                            </div>
                            <Button variant="go" disabled={patch.isPending}>
                                {patch.isPending ? "Saving…" : "Save changes"}
                            </Button>
                            {patch.isSuccess && <Message tone="ok" as="span">Saved.</Message>}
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
        <Panel className="scroll adm-players">
            <Input type="search" aria-label="Find a player" placeholder="Find a player by name" value={find} onChange={(e) => setFind(e.target.value)} />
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
                                        <Button variant="ghost" aria-expanded={open} onClick={() => setOpenId(open ? null : u.user_id)}>
                                            {open ? "Close" : "Add funds"}
                                        </Button>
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
        </Panel>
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
                    <Panel className="scroll">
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
                    </Panel>
                )}
                {ledgers.data && <CreateMarket ledgers={ledgers.data} />}
            </section>

            <section className="adm-section" aria-labelledby="adm-l">
                <h2 id="adm-l" className="adm-h">
                    Assets
                </h2>
                {ledgers.isError && <ErrorNote error={ledgers.error} />}
                {ledgers.data && ledgers.data.length > 0 && (
                    <Panel className="scroll">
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
                    </Panel>
                )}
                <CreateLedger />
            </section>
        </div>
    );
}
