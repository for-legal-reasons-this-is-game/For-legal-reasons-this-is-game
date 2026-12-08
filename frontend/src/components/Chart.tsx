import { useEffect, useMemo, useRef, useState } from "react";
import {
    CandlestickSeries,
    ColorType,
    createChart,
    type IChartApi,
    type ISeriesApi,
    type UTCTimestamp,
} from "lightweight-charts";
import { INTERVALS, toCandles, type Tick } from "../lib/candles";

const LIME = "#b6ff2e";
const ALARM = "#ff4d68";

export function Chart({ ticks, priceDecimals }: { ticks: Tick[]; priceDecimals: number }) {
    const box = useRef<HTMLDivElement>(null);
    const chart = useRef<IChartApi | null>(null);
    const series = useRef<ISeriesApi<"Candlestick"> | null>(null);
    const [interval, setInterval_] = useState<(typeof INTERVALS)[number]>(INTERVALS[1]);
    const fitted = useRef(false);

    useEffect(() => {
        if (!box.current) return;
        const c = createChart(box.current, {
            autoSize: true,
            layout: {
                background: { type: ColorType.Solid, color: "transparent" },
                textColor: "#92ad98",
                fontFamily: "'Martian Mono Variable', ui-monospace, monospace",
                // follows the page's own size, which grows with the window
                fontSize: Math.round(parseFloat(getComputedStyle(document.documentElement).fontSize) * 0.7),
            },
            grid: { vertLines: { color: "rgba(182,255,46,0.07)" }, horzLines: { color: "rgba(182,255,46,0.07)" } },
            rightPriceScale: { borderColor: "rgba(182,255,46,0.25)" },
            timeScale: { borderColor: "rgba(182,255,46,0.25)", timeVisible: true, secondsVisible: false },
            crosshair: { vertLine: { color: "#7c987f" }, horzLine: { color: "#7c987f" } },
        });
        const s = c.addSeries(CandlestickSeries, {
            upColor: LIME,
            borderUpColor: LIME,
            wickUpColor: LIME,
            downColor: ALARM,
            borderDownColor: ALARM,
            wickDownColor: ALARM,
        });
        chart.current = c;
        series.current = s;
        return () => {
            c.remove();
            chart.current = null;
            series.current = null;
            fitted.current = false;
        };
    }, []);

    const candles = useMemo(() => toCandles(ticks, interval.seconds), [ticks, interval]);

    useEffect(() => {
        const s = series.current;
        if (!s) return;
        s.applyOptions({
            priceFormat: { type: "price", precision: priceDecimals, minMove: 1 / 10 ** priceDecimals },
        });
        s.setData(candles.map((c) => ({ ...c, time: c.time as UTCTimestamp })));
        if (!fitted.current && candles.length > 0) {
            chart.current?.timeScale().fitContent();
            fitted.current = true;
        }
    }, [candles, priceDecimals]);

    // a new interval changes the number of candles, so fit again
    useEffect(() => {
        fitted.current = false;
    }, [interval]);

    return (
        <div>
            <div role="group" aria-label="Candle size" style={{ display: "flex", gap: "0.35rem", marginBottom: "0.6rem" }}>
                {INTERVALS.map((i) => (
                    <button
                        key={i.label}
                        className={`btn ${i === interval ? "btn-go" : ""}`}
                        aria-pressed={i === interval}
                        onClick={() => setInterval_(i)}>
                        {i.label}
                    </button>
                ))}
            </div>
            <div style={{ position: "relative" }}>
                <div ref={box} className="chart-box" />
                {candles.length === 0 && (
                    <p
                        className="dim"
                        style={{ position: "absolute", inset: 0, display: "grid", placeItems: "center", pointerEvents: "none" }}>
                        No trades to draw yet.
                    </p>
                )}
            </div>
        </div>
    );
}
