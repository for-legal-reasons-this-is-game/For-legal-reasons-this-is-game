import { useQuery } from "@tanstack/react-query";
import { api } from "../api";
import type { Account } from "../types/Account";
import type { Ledger } from "../types/Ledger";

export type WalletAccount = Account & { symbol: string | null; ledger: Ledger | null };

export function useLedgers() {
    return useQuery({
        queryKey: ["ledgers"],
        queryFn: api.ledgers.list,
        staleTime: 60_000,
    });
}

// Every account of a user, following the pages to the end. The key starts with "accounts" so that
// anything which invalidates accounts (deposit, close, a new order) refreshes the list too.
async function allAccounts(userId: string): Promise<Account[]> {
    const all: Account[] = [];
    let cursor: string | null = null;
    do {
        const page = await api.users.accounts(userId, { limit: 100, cursor });
        all.push(...page.items);
        cursor = page.next_cursor;
    } while (cursor);
    return all;
}

export function useWalletAccounts(userId: string) {
    const ledgers = useLedgers();
    const list = useQuery({
        queryKey: ["accounts", "list", userId],
        queryFn: () => allAccounts(userId),
        // a new account starts as "processing"; keep looking until none is
        refetchInterval: (q) => (q.state.data?.some((a) => a.account_status === "processing") ? 2000 : false),
    });

    const accounts: WalletAccount[] = (list.data ?? []).map((a) => {
        const ledger = ledgers.data?.find((l) => l.ledger_id === a.account_ledger_id) ?? null;
        return { ...a, symbol: ledger?.symbol ?? null, ledger };
    });
    return {
        accounts,
        isPending: ledgers.isPending || list.isPending,
        error: list.error ?? ledgers.error,
    };
}
