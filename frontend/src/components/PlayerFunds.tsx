import { useQuery } from "@tanstack/react-query";
import { api } from "../api";
import { useWalletAccounts, type WalletAccount } from "../lib/accounts";
import { money, words } from "../lib/format";
import { ChipFace } from "./Chips";
import { DepositForm } from "./DepositForm";
import { Empty, ErrorNote } from "./Note";
import { Chip } from "../ui/Chip";

function Funded({ account }: { account: WalletAccount }) {
    const pos = useQuery({
        queryKey: ["accounts", account.account_id, "position"],
        queryFn: () => api.accounts.position(account.account_id),
        refetchInterval: 8000,
    });
    return (
        <li>
            <ChipFace label={account.symbol?.slice(0, 1)} />
            <p>
                <strong>{money(pos.data?.net_posted, Math.min(account.ledger?.decimals ?? 2, 8))}</strong> {account.symbol}
                <span className="dim">{account.account_name}</span>
            </p>
            {account.account_status === "active" ? <DepositForm account={account} /> : <Chip>{words(account.account_status)}</Chip>}
        </li>
    );
}

// One player's accounts, each with a deposit form.
export function PlayerFunds({ userId, name }: { userId: string; name: string }) {
    const { accounts, isPending, error } = useWalletAccounts(userId);
    if (error) return <ErrorNote error={error} />;
    if (isPending) return <p className="dim">Counting {name}’s chips…</p>;
    if (accounts.length === 0)
        return (
            <Empty title={`${name} has no accounts yet`}>
                Players open their own accounts from their wallet. The house can only put money into one that exists.
            </Empty>
        );
    return (
        <ul className="funds adm-form">
            {accounts.map((a) => (
                <Funded key={a.account_id} account={a} />
            ))}
        </ul>
    );
}
