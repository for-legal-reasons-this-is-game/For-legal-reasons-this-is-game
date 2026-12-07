// Amounts arrive as decimal strings. They are only shown here, never calculated with,
// except for the display-only estimates in the ticket (Number is fine for those).

export function trimDecimals(value: string, max: number): string {
    const [int, frac = ""] = value.split(".");
    const f = frac.slice(0, max).replace(/0+$/, "");
    return f ? `${int}.${f}` : int;
}

export function groupInt(value: string): string {
    const neg = value.startsWith("-");
    const [int, frac] = (neg ? value.slice(1) : value).split(".");
    const g = int.replace(/\B(?=(\d{3})+(?!\d))/g, ",");
    return `${neg ? "-" : ""}${g}${frac !== undefined ? "." + frac : ""}`;
}

// 1234.5 -> "1,234.50" with exactly `decimals` places (string based, no rounding).
export function money(value: string | null | undefined, decimals = 2): string {
    if (value === null || value === undefined) return "–";
    const [int, frac = ""] = value.split(".");
    const f = (frac + "0".repeat(decimals)).slice(0, decimals);
    return groupInt(decimals > 0 ? `${int}.${f}` : int);
}

export function percent(value: string | null | undefined): string {
    if (value === null || value === undefined) return "–";
    const n = Number(value);
    if (!Number.isFinite(n)) return "–";
    return `${n > 0 ? "+" : ""}${n.toFixed(2)}%`;
}

export function direction(value: string | null | undefined): "up" | "down" | "flat" {
    const n = Number(value);
    if (!value || !Number.isFinite(n) || n === 0) return "flat";
    return n > 0 ? "up" : "down";
}

export function shortId(id: string): string {
    return id.slice(0, 8);
}

export function timeOf(iso: string): string {
    const d = new Date(iso);
    if (Number.isNaN(d.getTime())) return iso;
    return d.toLocaleTimeString([], { hour12: false });
}

export function dateTimeOf(iso: string): string {
    const d = new Date(iso);
    if (Number.isNaN(d.getTime())) return iso;
    return d.toLocaleString([], {
        month: "short",
        day: "numeric",
        hour: "2-digit",
        minute: "2-digit",
        hour12: false,
    });
}

export function words(s: string): string {
    return s.replace(/_/g, " ");
}
