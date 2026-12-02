import { useId, useState, type FormEvent } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import { api, errorMessage } from "@/api";
import { marketQueries } from "@/api/queries";
import { DecimalField } from "@/components/DecimalField";
import { Button } from "@/components/ui/button";
import {
    Dialog,
    DialogContent,
    DialogDescription,
    DialogFooter,
    DialogHeader,
    DialogTitle,
} from "@/components/ui/dialog";
import { Label } from "@/components/ui/label";
import {
    Select,
    SelectContent,
    SelectItem,
    SelectTrigger,
    SelectValue,
} from "@/components/ui/select";
import {
    MARKET_STATUS_HINTS,
    MARKET_STATUS_LABELS,
} from "@/features/market/market-status";
import { toUnits } from "@/lib/decimal";
import type { Market } from "@/types/Market";
import type { MarketStatus } from "@/types/MarketStatus";
import type { MarketUpdatePayload } from "@/types/MarketUpdatePayload";
import { amountError, feeError, feeHint, MAKER, TAKER } from "./market-rules";

type Form = {
    status: MarketStatus;
    min_base_quantity: string;
    min_quote_quantity: string;
    quantity_step: string;
    price_step: string;
    maker_fee_bps: string;
    taker_fee_bps: string;
};
type Errors = Partial<Record<keyof Form, string>>;

const STATUSES = Object.keys(MARKET_STATUS_LABELS) as MarketStatus[];

// Each field's name in the toast that lists what changed
const NAMES: Record<keyof Form, string> = {
    status: "status",
    min_base_quantity: "smallest amount",
    min_quote_quantity: "smallest value",
    quantity_step: "amount step",
    price_step: "price step",
    maker_fee_bps: "maker fee",
    taker_fee_bps: "taker fee",
};

// "0.00010000" -> "0.0001", for an input the user edits
function plain(value: string): string {
    return value.includes(".") ? value.replace(/0+$/, "").replace(/\.$/, "") : value;
}

// "status", "status and maker fee", "status, maker fee and taker fee"
function list(items: string[]): string {
    return items.length < 2
        ? items.join("")
        : `${items.slice(0, -1).join(", ")} and ${items[items.length - 1]}`;
}

// Changes a market's status, order rules or fees (PATCH /markets/{symbol}, update_market in
// backend/src/v1.rs): only the fields that changed are sent. The symbol, the two assets and
// the price decimals stay as they are. Opened from the market setup table, which closes it
// with `onClose`.
export function EditMarketDialog({
    market,
    onClose,
}: {
    market: Market;
    onClose: () => void;
}) {
    const base = market.base_asset;
    const quote = market.quote_asset;
    const [form, setForm] = useState<Form>({
        status: market.status,
        min_base_quantity: plain(market.min_base_quantity),
        min_quote_quantity: plain(market.min_quote_quantity),
        quantity_step: plain(market.quantity_step),
        price_step: plain(market.price_step),
        maker_fee_bps: String(market.maker_fee_bps),
        taker_fee_bps: String(market.taker_fee_bps),
    });
    const [errors, setErrors] = useState<Errors>({});
    const [unchanged, setUnchanged] = useState(false);
    const id = useId();

    const queryClient = useQueryClient();
    const update = useMutation({
        mutationFn: (payload: MarketUpdatePayload) =>
            api.markets.update(market.symbol, payload),
        onSuccess: (updated, payload) => {
            queryClient.setQueryData(marketQueries.list().queryKey, (markets) =>
                markets?.map((m) => (m.market_id === updated.market_id ? updated : m)),
            );
            // the trade page, its order form and the markets list read the market too
            void queryClient.invalidateQueries({ queryKey: ["markets"] });
            const changed = (Object.keys(payload) as (keyof Form)[]).filter(
                (field) => payload[field] !== null,
            );
            toast.success("Market updated", {
                description: `${updated.symbol}: ${list(changed.map((f) => NAMES[f]))} changed.`,
            });
            onClose();
        },
    });

    function change(field: keyof Form, value: string) {
        setForm((prev) => ({ ...prev, [field]: value }));
        setErrors((prev) => ({ ...prev, [field]: undefined }));
        setUnchanged(false);
        // the backend's answer was about the old values
        if (update.isError) update.reset();
    }

    // An amount the backend gets only if it's another one than now: compared in units, so
    // "0.10" and "0.1" are the same
    function ifChanged(value: string, now: string, decimals: number): string | null {
        return toUnits(value, decimals) === toUnits(now, decimals) ? null : value.trim();
    }

    function handleSubmit(event: FormEvent<HTMLFormElement>) {
        event.preventDefault();
        // the dialog is rendered outside the form's page, but its events still bubble
        // through React to whatever contains it
        event.stopPropagation();
        const found: Errors = {
            min_base_quantity: amountError(
                form.min_base_quantity,
                base.decimals,
                "Enter the smallest amount an order can have.",
            ),
            min_quote_quantity: amountError(
                form.min_quote_quantity,
                quote.decimals,
                "Enter the smallest value an order can have.",
            ),
            quantity_step: amountError(
                form.quantity_step,
                base.decimals,
                "Enter the step amounts go in.",
            ),
            price_step: amountError(
                form.price_step,
                market.price_decimals,
                "Enter the step prices go in.",
            ),
            maker_fee_bps: feeError(form.maker_fee_bps),
            taker_fee_bps: feeError(form.taker_fee_bps),
        };
        setErrors(found);
        if (Object.values(found).some(Boolean)) return;

        const maker = Number(form.maker_fee_bps);
        const taker = Number(form.taker_fee_bps);
        const payload: MarketUpdatePayload = {
            status: form.status === market.status ? null : form.status,
            min_base_quantity: ifChanged(
                form.min_base_quantity,
                market.min_base_quantity,
                base.decimals,
            ),
            min_quote_quantity: ifChanged(
                form.min_quote_quantity,
                market.min_quote_quantity,
                quote.decimals,
            ),
            quantity_step: ifChanged(
                form.quantity_step,
                market.quantity_step,
                base.decimals,
            ),
            price_step: ifChanged(
                form.price_step,
                market.price_step,
                market.price_decimals,
            ),
            maker_fee_bps: maker === market.maker_fee_bps ? null : maker,
            taker_fee_bps: taker === market.taker_fee_bps ? null : taker,
        };
        // the backend answers 400 to a request that changes nothing
        if (Object.values(payload).every((value) => value === null)) {
            setUnchanged(true);
            return;
        }
        update.mutate(payload);
    }

    return (
        <Dialog open onOpenChange={(open) => !open && onClose()}>
            {/* a long form: on short screens the dialog scrolls */}
            <DialogContent className="max-h-[calc(100svh-2rem)] overflow-y-auto sm:max-w-2xl">
                <form onSubmit={handleSubmit} noValidate className="grid gap-5">
                    <DialogHeader>
                        <DialogTitle>Edit {market.symbol}</DialogTitle>
                        <DialogDescription>
                            {base.name} in {quote.name}. Its symbol, assets and price
                            decimals ({market.price_decimals}) can't change.
                        </DialogDescription>
                    </DialogHeader>

                    <div className="grid gap-1.5">
                        <Label htmlFor={`${id}-status`}>Status</Label>
                        <Select
                            value={form.status}
                            onValueChange={(status) => change("status", status)}>
                            <SelectTrigger
                                id={`${id}-status`}
                                className="w-full sm:w-64"
                                aria-describedby={`${id}-status-note`}>
                                <SelectValue />
                            </SelectTrigger>
                            <SelectContent>
                                {STATUSES.map((status) => (
                                    <SelectItem key={status} value={status}>
                                        {MARKET_STATUS_LABELS[status]}
                                    </SelectItem>
                                ))}
                            </SelectContent>
                        </Select>
                        <p
                            id={`${id}-status-note`}
                            className="text-xs text-muted-foreground">
                            {MARKET_STATUS_HINTS[form.status]}
                        </p>
                    </div>

                    <fieldset className="grid gap-4 sm:grid-cols-2">
                        <legend className="mb-3 font-medium">Order rules</legend>
                        <DecimalField
                            id={`${id}-min-base`}
                            label="Smallest amount"
                            unit={base.symbol}
                            value={form.min_base_quantity}
                            onChange={(value) => change("min_base_quantity", value)}
                            error={errors.min_base_quantity}
                            hint="An order can't be for less."
                        />
                        <DecimalField
                            id={`${id}-min-quote`}
                            label="Smallest value"
                            unit={quote.symbol}
                            value={form.min_quote_quantity}
                            onChange={(value) => change("min_quote_quantity", value)}
                            error={errors.min_quote_quantity}
                            hint="An order can't be worth less."
                        />
                        <DecimalField
                            id={`${id}-quantity-step`}
                            label="Amount step"
                            unit={base.symbol}
                            value={form.quantity_step}
                            onChange={(value) => change("quantity_step", value)}
                            error={errors.quantity_step}
                            hint="Amounts must be multiples of it."
                        />
                        <DecimalField
                            id={`${id}-price-step`}
                            label="Price step"
                            unit={quote.symbol}
                            value={form.price_step}
                            onChange={(value) => change("price_step", value)}
                            error={errors.price_step}
                            hint="Prices must be multiples of it."
                        />
                    </fieldset>

                    <fieldset className="grid gap-4 sm:grid-cols-2">
                        <legend className="mb-3 font-medium">Fees</legend>
                        <DecimalField
                            id={`${id}-maker-fee`}
                            label="Maker fee"
                            unit="bps"
                            inputMode="numeric"
                            value={form.maker_fee_bps}
                            onChange={(value) => change("maker_fee_bps", value)}
                            error={errors.maker_fee_bps}
                            hint={feeHint(form.maker_fee_bps, MAKER)}
                        />
                        <DecimalField
                            id={`${id}-taker-fee`}
                            label="Taker fee"
                            unit="bps"
                            inputMode="numeric"
                            value={form.taker_fee_bps}
                            onChange={(value) => change("taker_fee_bps", value)}
                            error={errors.taker_fee_bps}
                            hint={feeHint(form.taker_fee_bps, TAKER)}
                        />
                    </fieldset>

                    {unchanged && (
                        <p role="alert" className="text-destructive">
                            Nothing to save yet: change a field first.
                        </p>
                    )}
                    {update.isError && (
                        <p role="alert" className="text-destructive">
                            {errorMessage(update.error, {
                                400: `The new values weren't taken. Amounts and steps need more than 0, with at most ${base.decimals} decimals for ${base.symbol}, ${quote.decimals} for ${quote.symbol} and ${market.price_decimals} for prices.`,
                                404: "This market doesn't exist any more.",
                                409: "Its status can't change until the trading engine has confirmed the market. Try again in a moment.",
                            })}
                        </p>
                    )}
                    <DialogFooter>
                        <Button type="submit" disabled={update.isPending}>
                            {update.isPending ? "Saving..." : "Save changes"}
                        </Button>
                    </DialogFooter>
                </form>
            </DialogContent>
        </Dialog>
    );
}
