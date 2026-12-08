import { useRef, useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { uuidv7 } from "uuidv7";
import { api } from "../api";
import type { WalletAccount } from "../lib/accounts";
import { ErrorNote } from "./Note";

// House only: the backend refuses deposits from anyone else.
export function DepositForm({ account }: { account: WalletAccount }) {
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
            <button className="btn btn-go" disabled={dep.isPending || amount.trim() === ""}>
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
