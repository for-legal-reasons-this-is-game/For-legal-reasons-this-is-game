import { useCallback, useMemo, useState } from "react";
import { useQueries, useQuery } from "@tanstack/react-query";
import { api } from "../api";
import type { Account } from "../types/Account";
import type { Ledger } from "../types/Ledger";

// The API has no "list my accounts" route. So the wallet remembers the account ids this browser
// created or was told about (localStorage, per user), and adds every account that appears on the
// user's own orders.
const key = (userId: string) => `flrtig.accounts.${userId}`;

function read(userId: string): string[] {
    try {
        const raw = localStorage.getItem(key(userId));
        const parsed: unknown = raw ? JSON.parse(raw) : [];
        return Array.isArray(parsed) ? parsed.filter((x): x is string => typeof x === "string") : [];
    } catch {
        return [];
    }
}

export function useKnownAccountIds(userId: string) {
    const [stored, setStored] = useState<string[]>(() => read(userId));

    // Account ids on the newest orders. Only a hint for discovery, so one page is enough.
    const orders = useQuery({
        queryKey: ["users", userId, "orders", "ids"],
        queryFn: () =>
            api.users.orders(userId, { market: null, status: null, limit: 100, cursor: null }),
    });

    const remember = useCallback(
        (id: string) => {
            setStored((cur) => {
                if (cur.includes(id)) return cur;
                const next = [...cur, id];
                localStorage.setItem(key(userId), JSON.stringify(next));
                return next;
            });
        },
        [userId],
    );

    const ids = useMemo(() => {
        const set = new Set(stored);
        for (const o of orders.data?.items ?? []) {
            set.add(o.base_account_id);
            set.add(o.quote_account_id);
        }
        return [...set];
    }, [stored, orders.data]);

    return { ids, remember };
}

export type WalletAccount = Account & { symbol: string | null; ledger: Ledger | null };

export function useLedgers() {
    return useQuery({
        queryKey: ["ledgers"],
        queryFn: api.ledgers.list,
        staleTime: 60_000,
    });
}

export function useWalletAccounts(userId: string) {
    const { ids, remember } = useKnownAccountIds(userId);
    const ledgers = useLedgers();
    const results = useQueries({
        queries: ids.map((id) => ({
            queryKey: ["accounts", id],
            queryFn: () => api.accounts.get(id),
            retry: false,
        })),
    });

    const accounts: WalletAccount[] = [];
    results.forEach((r) => {
        const a = r.data;
        if (!a || a.account_user_id !== userId) return;
        const ledger = ledgers.data?.find((l) => l.ledger_id === a.account_ledger_id) ?? null;
        accounts.push({ ...a, symbol: ledger?.symbol ?? null, ledger });
    });
    return {
        accounts,
        remember,
        isPending: ledgers.isPending || results.some((r) => r.isPending),
    };
}
