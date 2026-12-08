import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api } from "../api";
import type { DailyReward } from "../types/DailyReward";
import type { Ledger } from "../types/Ledger";
import { trimDecimals } from "../lib/format";
import { ErrorNote } from "./Note";
import { Button } from "../ui/Button";
import { Input } from "../ui/Input";
import { Panel } from "../ui/Panel";
import { Select } from "../ui/Select";

function Day({ day, current, ledgers }: { day: number; current: DailyReward | undefined; ledgers: Ledger[] }) {
    const qc = useQueryClient();
    const enabled = ledgers.filter((l) => l.enabled);
    const [asset, setAsset] = useState(current?.asset ?? (enabled.some((l) => l.symbol === "EUR") ? "EUR" : (enabled[0]?.symbol ?? "")));
    const [amount, setAmount] = useState(current ? trimDecimals(current.amount, 2) : "");
    const save = useMutation({
        mutationFn: () => api.rewards.setDay(day, { asset, amount: amount.trim() }),
        onSuccess: () => void qc.invalidateQueries({ queryKey: ["rewards"] }),
    });
    const changed = !current || current.asset !== asset || Number(current.amount) !== Number(amount);
    return (
        <form
            className="prize"
            onSubmit={(e) => {
                e.preventDefault();
                save.mutate();
            }}>
            <h3>Day {day}</h3>
            <Input inputMode="decimal" aria-label={`Day ${day} amount`} placeholder="0" value={amount} onChange={(e) => setAmount(e.target.value)} />
            <Select aria-label={`Day ${day} asset`} value={asset} onChange={(e) => setAsset(e.target.value)}>
                {enabled.map((l) => (
                    <option key={l.symbol} value={l.symbol}>
                        {l.symbol}
                    </option>
                ))}
            </Select>
            <Button disabled={save.isPending || !changed || amount.trim() === "" || !asset}>
                {save.isPending ? "Saving…" : changed ? "Save" : "Saved"}
            </Button>
            {save.isError && <ErrorNote error={save.error} overrides={{ 400: "That amount isn’t valid for this asset." }} />}
        </form>
    );
}

// What each day of the 7-day streak pays.
export function DailyPrizes({ ledgers }: { ledgers: Ledger[] }) {
    const days = useQuery({ queryKey: ["rewards", "days"], queryFn: api.rewards.days });
    if (days.isError) return <ErrorNote error={days.error} />;
    if (!days.data) return <p className="dim">Loading the prizes…</p>;
    return (
        <Panel className="prizes">
            {Array.from({ length: 7 }, (_, i) => {
                const current = days.data.find((d) => d.day === i + 1);
                return <Day key={`${i}-${current?.asset}-${current?.amount}`} day={i + 1} current={current} ledgers={ledgers} />;
            })}
        </Panel>
    );
}
