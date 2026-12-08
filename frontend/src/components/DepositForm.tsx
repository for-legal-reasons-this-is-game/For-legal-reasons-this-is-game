import { useRef, useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { uuidv7 } from "uuidv7";
import { api } from "../api";
import type { WalletAccount } from "../lib/accounts";
import { ErrorNote } from "./Note";
import { Button } from "../ui/Button";
import { Field } from "../ui/Field";
import { Input } from "../ui/Input";
import { Message } from "../ui/Message";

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
            <Field label="Add funds" suffix={account.symbol}>
                <Input inputMode="decimal" placeholder="0.00" value={amount} onChange={(e) => setAmount(e.target.value)} />
            </Field>
            <Button variant="go" disabled={dep.isPending || amount.trim() === ""}>
                {dep.isPending ? "Adding…" : "Add funds"}
            </Button>
            {dep.isSuccess && <Message tone="ok" as="span">Funds added.</Message>}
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
