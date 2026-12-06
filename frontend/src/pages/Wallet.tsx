import { useRef, useState } from "react";
import { useMutation, useQueries, useQuery, useQueryClient } from "@tanstack/react-query";
import { uuidv7 } from "uuidv7";
import { api } from "../api";
import type { Me } from "../types/Me";
import { useLedgers, useWalletAccounts, type WalletAccount } from "../lib/accounts";
import { Empty, ErrorNote } from "../components/Note";
import { dateTimeOf, money, words } from "../lib/format";
import "./Wallet.css";

function Transfers({ accountId, decimals }: { accountId: string; decimals: number }) {
    // cursors of the pages loaded so far; every page stays on screen
    const [cursors, setCursors] = useState<(string | null)[]>([null]);
    const pages = useQueries({
        queries: cursors.map((cursor) => ({
            queryKey: ["accounts", accountId, "transfers", cursor],
            queryFn: () => api.accounts.transfers(accountId, { limit: 10, cursor }),
        })),
    });
    const failed = pages.find((p) => p.isError);
    if (failed?.error) return <ErrorNote error={failed.error} />;
    const items = pages.flatMap((p) => p.data?.items ?? []);
    const next = pages[pages.length - 1].data?.next_cursor ?? null;
    if (pages[0].isPending) return <p className="dim">Loading history…</p>;
    if (items.length === 0) return <p className="dim">No movements yet.</p>;
    return (
        <>
        <table className="table">
            <tbody>
                {items.map((t) => (
                    <tr key={t.transfer_id}>
                        <td className="dim">{dateTimeOf(t.timestamp)}</td>
                        <td>{words(t.kind)}</td>
                        <td className={`r ${t.direction === "in" ? "up" : "down"}`}>
                            {t.direction === "in" ? "+" : "−"}
                            {money(t.amount, decimals)}
                        </td>
                    </tr>
                ))}
            </tbody>
        </table>
        {next && (
            <button className="btn" style={{ marginTop: "0.6rem" }} disabled={pages[pages.length - 1].isPending} onClick={() => setCursors((c) => [...c, next])}>
                Show older
            </button>
        )}
        </>
    );
}

function DepositForm({ account }: { account: WalletAccount }) {
    const qc = useQueryClient();
    const [amount, setAmount] = useState("");
    const keyRef = useRef(uuidv7());
    const dep = useMutation({
        mutationFn: () => api.accounts.deposit(account.account_id, { idempotency_key: keyRef.current, amount: amount.trim() }),
        onSuccess: () => {
            keyRef.current = uuidv7();
            setAmount("");
            void qc.invalidateQueries({ queryKey: ["accounts", account.account_id] });
        },
    });
    return (
        <form
            className="dep"
            onSubmit={(e) => {
                e.preventDefault();
                dep.mutate();
            }}>
            <label className="field">
                <span>Add funds</span>
                <span className="input-wrap">
                    <input className="input" inputMode="decimal" placeholder="0.00" value={amount} onChange={(e) => setAmount(e.target.value)} />
                    <span className="suffix">{account.symbol}</span>
                </span>
            </label>
            <button className="btn btn-gold" disabled={dep.isPending || amount.trim() === ""}>
                {dep.isPending ? "Adding…" : "Add funds"}
            </button>
            {dep.isSuccess && <span className="msg msg-ok">Funds added.</span>}
            {dep.isError && (
                <ErrorNote
                    error={dep.error}
                    overrides={{
                        403: "Only the house can add funds to an account.",
                        409: "This account can’t take deposits right now.",
                        400: "That amount isn’t valid for this asset.",
                    }}
                />
            )}
        </form>
    );
}

function AccountSettings({ account }: { account: WalletAccount }) {
    const qc = useQueryClient();
    const [asking, setAsking] = useState(false);
    const done = () => void qc.invalidateQueries({ queryKey: ["accounts"] });
    const close = useMutation({ mutationFn: () => api.accounts.close(account.account_id), onSuccess: () => { setAsking(false); done(); } });
    const reopen = useMutation({ mutationFn: () => api.accounts.reopen(account.account_id), onSuccess: done });
    const err = close.error ?? reopen.error;
    return (
        <div className="acct-settings">
            {!asking ? (
                <>
                    <button className="btn btn-ghost" onClick={() => setAsking(true)}>
                        Close account
                    </button>
                    <button className="btn btn-ghost" disabled={reopen.isPending} onClick={() => reopen.mutate()}>
                        {reopen.isPending ? "Reopening…" : "Reopen account"}
                    </button>
                </>
            ) : (
                <>
                    <span className="fine">Are you sure? Your next big win could be one trade away.</span>
                    <button className="btn btn-gold" onClick={() => setAsking(false)}>
                        Keep it open
                    </button>
                    <button className="btn btn-ghost" disabled={close.isPending} onClick={() => close.mutate()}>
                        {close.isPending ? "Closing…" : "Close it anyway"}
                    </button>
                </>
            )}
            {reopen.isSuccess && <span className="msg msg-ok">Account is open.</span>}
            {close.isSuccess && <span className="msg msg-ok">Account closed.</span>}
            {err && <ErrorNote error={err} />}
        </div>
    );
}

function AccountCard({ account, me }: { account: WalletAccount; me: Me }) {
    const [open, setOpen] = useState(false);
    const pos = useQuery({
        queryKey: ["accounts", account.account_id, "position"],
        queryFn: () => api.accounts.position(account.account_id),
        refetchInterval: 8000,
    });
    const dec = account.ledger?.decimals ?? 2;
    const balance = pos.data?.net_posted;
    const pending = pos.data ? Number(pos.data.credits_pending) - Number(pos.data.debits_pending) : 0;
    return (
        <article className="panel acct">
            <header>
                <h3>{account.symbol ?? "…"}</h3>
                <span className="dim">{account.account_name}</span>
                {account.account_status !== "active" && <span className="chip">{words(account.account_status)}</span>}
            </header>
            <p className="bal num">{pos.isError ? "–" : money(balance, Math.min(dec, 8))}</p>
            <p className="fine num">
                {pos.data && pending !== 0 ? `${pending > 0 ? "+" : "−"}${Math.abs(pending)} on the way. ` : ""}
                Balances shown are on paper until an order fills.
            </p>
            {me.role === "admin" && account.account_status === "active" ? (
                <DepositForm account={account} />
            ) : (
                <p className="fine">Deposits are made by the house.</p>
            )}
            <button className="btn btn-ghost" aria-expanded={open} onClick={() => setOpen(!open)}>
                {open ? "Hide history" : "Show history"}
            </button>
            {open && <Transfers accountId={account.account_id} decimals={dec} />}
            <AccountSettings account={account} />
        </article>
    );
}

function OpenAccount({ me, owned, remember }: { me: Me; owned: string[]; remember: (id: string) => void }) {
    const qc = useQueryClient();
    const ledgers = useLedgers();
    const free = (ledgers.data ?? []).filter((l) => l.enabled && !owned.includes(l.symbol));
    const [symbol, setSymbol] = useState("");
    const [name, setName] = useState("");
    const chosen = symbol || free[0]?.symbol || "";
    const create = useMutation({
        mutationFn: () => api.users.createAccount(me.user_id, { name: name.trim() || `${chosen} wallet`, ledger_symbol: chosen }),
        onSuccess: (a) => {
            remember(a.account_id);
            setName("");
            void qc.invalidateQueries({ queryKey: ["accounts"] });
        },
    });
    if (ledgers.isSuccess && free.length === 0) return null;
    return (
        <form
            className="panel open"
            onSubmit={(e) => {
                e.preventDefault();
                create.mutate();
            }}>
            <h2>Open an account</h2>
            <p className="dim">One account per asset. You need both sides of a market to trade it.</p>
            <label className="field">
                <span>Asset</span>
                <select className="input" value={chosen} onChange={(e) => setSymbol(e.target.value)}>
                    {free.map((l) => (
                        <option key={l.symbol} value={l.symbol}>
                            {l.symbol} · {l.name}
                        </option>
                    ))}
                </select>
            </label>
            <label className="field">
                <span>Name (optional)</span>
                <input className="input" value={name} placeholder={`${chosen} wallet`} onChange={(e) => setName(e.target.value)} />
            </label>
            <button className="btn btn-gold" disabled={!chosen || create.isPending}>
                {create.isPending ? "Opening…" : "Open account"}
            </button>
            {create.isError && <ErrorNote error={create.error} overrides={{ 409: "You already have an account for this asset." }} />}
        </form>
    );
}

function AddById({ me, remember }: { me: Me; remember: (id: string) => void }) {
    const qc = useQueryClient();
    const [id, setId] = useState("");
    const [notMine, setNotMine] = useState(false);
    const find = useMutation({
        mutationFn: () => api.accounts.get(id.trim()),
        onSuccess: (a) => {
            setNotMine(a.account_user_id !== me.user_id);
            if (a.account_user_id === me.user_id) {
                remember(a.account_id);
                setId("");
                void qc.invalidateQueries({ queryKey: ["accounts"] });
            }
        },
    });
    return (
        <form
            className="addid"
            onSubmit={(e) => {
                e.preventDefault();
                find.mutate();
            }}>
            <label className="field">
                <span>Already have an account? Add it by ID</span>
                <input className="input" value={id} onChange={(e) => setId(e.target.value)} placeholder="Account ID" />
            </label>
            <button className="btn" disabled={!id.trim() || find.isPending}>
                Add
            </button>
            {notMine && <div className="msg msg-error">That account isn’t yours.</div>}
            {find.isError && <ErrorNote error={find.error} overrides={{ 404: "No account with that ID.", 403: "That account isn’t yours." }} />}
        </form>
    );
}

export function Wallet({ me }: { me: Me }) {
    const { accounts, remember, isPending } = useWalletAccounts(me.user_id);
    const owned = accounts.map((a) => a.symbol).filter((s): s is string => !!s);
    return (
        <div className="stack">
            <h1 className="sec-title">Your wallet</h1>
            {!isPending && accounts.length === 0 && (
                <div className="panel">
                    <Empty title="You’re one account away from the action">
                        Open an account for each asset you want to hold, then ask the house to fund it.
                    </Empty>
                </div>
            )}
            <div className="wallet-grid">
                {accounts.map((a) => (
                    <AccountCard key={a.account_id} account={a} me={me} />
                ))}
                <OpenAccount me={me} owned={owned} remember={remember} />
            </div>
            <AddById me={me} remember={remember} />
        </div>
    );
}
