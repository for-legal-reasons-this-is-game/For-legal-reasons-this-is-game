import type { Trade } from "../types/Trade";

export type Candle = {
    time: number; // seconds, start of bucket (UTC)
    open: number;
    high: number;
    low: number;
    close: number;
};

export type Tick = { price: string; time: string };

export const INTERVALS = [
    { label: "1m", seconds: 60 },
    { label: "5m", seconds: 300 },
    { label: "15m", seconds: 900 },
    { label: "1h", seconds: 3600 },
] as const;

// Builds candles for the chart from trades. Prices are only drawn here, so Number is fine.
export function toCandles(ticks: Tick[], seconds: number): Candle[] {
    const sorted = ticks
        .map((t) => ({ p: Number(t.price), s: Math.floor(Date.parse(t.time) / 1000) }))
        .filter((t) => Number.isFinite(t.p) && Number.isFinite(t.s))
        .sort((a, b) => a.s - b.s);
    const out: Candle[] = [];
    for (const t of sorted) {
        const bucket = Math.floor(t.s / seconds) * seconds;
        const last = out[out.length - 1];
        if (last && last.time === bucket) {
            last.high = Math.max(last.high, t.p);
            last.low = Math.min(last.low, t.p);
            last.close = t.p;
        } else {
            out.push({ time: bucket, open: t.p, high: t.p, low: t.p, close: t.p });
        }
    }
    return out;
}

export const tickOf = (t: Trade): Tick => ({ price: t.price, time: t.engine_time });
