import { toUnits } from "@/lib/decimal";
import { formatBps } from "@/lib/format";

// The checks and hints the create and edit market dialogs share. They follow the backend
// (create_market and update_market in backend/src/v1.rs), so most mistakes show at the
// field instead of as a 400.

export function wholeNumber(value: string): number | null {
    return /^\d{1,6}$/.test(value.trim()) ? Number(value) : null;
}

// An amount above 0 that fits `decimals`, or a message saying what's wrong
export function amountError(
    value: string,
    decimals: number,
    required: string,
): string | undefined {
    if (!value.trim()) return required;
    const units = toUnits(value, decimals);
    if (units === null || units === 0n)
        return `Enter an amount above 0, with at most ${decimals} decimals.`;
    return undefined;
}

// A fee in whole basis points, from 0 to 10,000 (100%)
export function feeError(value: string): string | undefined {
    const bps = wholeNumber(value);
    return bps === null || bps > 10_000
        ? "Enter whole basis points from 0 to 10,000."
        : undefined;
}

// Who pays each fee, for the hints
export const MAKER = "the order that was waiting";
export const TAKER = "the order that traded on arrival";

// A fee's percentage under its field, once it's a valid number
export function feeHint(value: string, who: string): string {
    const bps = wholeNumber(value);
    return bps !== null && bps <= 10_000
        ? `${formatBps(bps)} of each trade's value, paid by ${who}.`
        : `Paid by ${who}. 1 basis point is 0.01%.`;
}
