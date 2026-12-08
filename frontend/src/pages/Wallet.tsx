import { useState } from "react";
import { useMutation, useQueries, useQuery, useQueryClient } from "@tanstack/react-query";
import { api } from "../api";
import type { Me } from "../types/Me";
import { useLedgers, useWalletAccounts, type WalletAccount } from "../lib/accounts";
import { Empty, ErrorNote } from "../components/Note";
import { ChipFace } from "../components/Chips";
import { Pile } from "../components/Pile";
import { DepositForm } from "../components/DepositForm";
import { dateTimeOf, money, words } from "../lib/format";
import "./Wallet.css";
import { Button } from "../ui/Button";
import { Chip } from "../ui/Chip";
import { Field } from "../ui/Field";
import { Input } from "../ui/Input";
import { Message } from "../ui/Message";
import { Panel } from "../ui/Panel";
import { Select } from "../ui/Select";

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
        <div className="scroll">
        <table className="table tx">
            <tbody>
                {items.map((t) => (
                    <tr key={t.transfer_id}>
                        <td>
                            {words(t.kind)}
                            {/* the ledger counts in nanoseconds since 1970 */}
                            <span className="tx-when">{dateTimeOf(new Date(Number(t.timestamp) / 1e6).toISOString())}</span>
                        </td>
                        <td className={`r ${t.direction === "in" ? "up" : "down"}`}>
                            {t.direction === "in" ? "+" : "−"}
                            {money(t.amount, decimals)}
                        </td>
                    </tr>
                ))}
            </tbody>
        </table>
        </div>
        {next && (
            <Button className="mt-[0.6rem]" disabled={pages[pages.length - 1].isPending} onClick={() => setCursors((c) => [...c, next])}>
                Show older
            </Button>
        )}
        </>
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
                    <Button variant="ghost" onClick={() => setAsking(true)}>
                        Close account
                    </Button>
                    <Button variant="ghost" disabled={reopen.isPending} onClick={() => reopen.mutate()}>
                        {reopen.isPending ? "Reopening…" : "Reopen account"}
                    </Button>
                </>
            ) : (
                <>
                    <span className="fine">Are you sure? Your next big win could be one trade away.</span>
                    <Button variant="go" onClick={() => setAsking(false)}>
                        Keep it open
                    </Button>
                    <Button variant="ghost" disabled={close.isPending} onClick={() => close.mutate()}>
                        {close.isPending ? "Closing…" : "Close it anyway"}
                    </Button>
                </>
            )}
            {reopen.isSuccess && <Message tone="ok" as="span">Account is open.</Message>}
            {close.isSuccess && <Message tone="ok" as="span">Account closed.</Message>}
            {close.error?.status === 409 ? (
                <Message tone="error" role="alert">
                    Cancel your open orders first. This account still has money held for them.{" "}
                    <a href="#/orders">See your orders</a>.
                </Message>
            ) : (
                err && <ErrorNote error={err} />
            )}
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
        <Panel as="article" className="acct">
            <header>
                <ChipFace label={account.symbol?.slice(0, 1)} />
                <h3>{account.symbol ?? "…"}</h3>
                <span className="dim">{account.account_name}</span>
                {account.account_status !== "active" && <Chip>{words(account.account_status)}</Chip>}
            </header>
            <p className="bal num">{pos.isError ? "–" : money(balance, Math.min(dec, 8))}</p>
            <p className="fine">
                {pos.data && pending !== 0 ? `${pending > 0 ? "+" : "−"}${Math.abs(pending)} on the way. ` : ""}
                Balances shown are on paper until an order fills.
            </p>
            {me.role === "admin" && account.account_status === "active" ? (
                <DepositForm account={account} />
            ) : (
                <p className="fine">Deposits are made by the house.</p>
            )}
            <Button variant="ghost" aria-expanded={open} onClick={() => setOpen(!open)}>
                {open ? "Hide history" : "Show history"}
            </Button>
            {open && <Transfers accountId={account.account_id} decimals={dec} />}
            <AccountSettings account={account} />
        </Panel>
    );
}

function OpenAccount({ me, owned }: { me: Me; owned: string[] }) {
    const qc = useQueryClient();
    const ledgers = useLedgers();
    const free = (ledgers.data ?? []).filter((l) => l.enabled && !owned.includes(l.symbol));
    const [symbol, setSymbol] = useState("");
    const [name, setName] = useState("");
    const chosen = symbol || free[0]?.symbol || "";
    const create = useMutation({
        mutationFn: () => api.users.createAccount(me.user_id, { name: name.trim() || `${chosen} wallet`, ledger_symbol: chosen }),
        onSuccess: () => {
            setName("");
            void qc.invalidateQueries({ queryKey: ["accounts"] });
        },
    });
    if (ledgers.isSuccess && free.length === 0) return null;
    return (
        <Panel
            as="form" className="open"
            onSubmit={(e) => {
                e.preventDefault();
                create.mutate();
            }}>
            <h2>Open an account</h2>
            <p className="dim">One account per asset. You need both sides of a market to trade it.</p>
            <Field label="Asset">
                <Select value={chosen} onChange={(e) => setSymbol(e.target.value)}>
                    {free.map((l) => (
                        <option key={l.symbol} value={l.symbol}>
                            {l.symbol} · {l.name}
                        </option>
                    ))}
                </Select>
            </Field>
            <Field label="Name (optional)">
                <Input value={name} placeholder={`${chosen} wallet`} onChange={(e) => setName(e.target.value)} />
            </Field>
            <Button variant="go" disabled={!chosen || create.isPending}>
                {create.isPending ? "Opening…" : "Open account"}
            </Button>
            {create.isError && <ErrorNote error={create.error} overrides={{ 409: "You already have an account for this asset." }} />}
        </Panel>
    );
}

export function Wallet({ me }: { me: Me }) {
    const { accounts, isPending, error } = useWalletAccounts(me.user_id);
    const owned = accounts.map((a) => a.symbol).filter((s): s is string => !!s);
    return (
        <div className="stack">
            <h1 className="sec-title">Your wallet</h1>
            {error && <ErrorNote error={error} />}
            {isPending && <p className="dim">Counting your chips…</p>}
            {!isPending && !error && accounts.length === 0 && (
                <Panel>
                    <Empty title="You’re one account away from the action">
                        Open an account for each asset you want to hold, then ask the house to fund it.
                    </Empty>
                </Panel>
            )}
            {accounts.length > 0 && <Pile accounts={accounts} />}
            <div className="wallet-grid">
                {accounts.map((a) => (
                    <AccountCard key={a.account_id} account={a} me={me} />
                ))}
                {!isPending && !error && <OpenAccount me={me} owned={owned} />}
            </div>
        </div>
    );
}
