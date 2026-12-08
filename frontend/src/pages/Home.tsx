import { useQueries, useQuery } from "@tanstack/react-query";
import { api } from "../api";
import type { Me } from "../types/Me";
import { Reels } from "../components/Reels";
import { ErrorNote, Empty } from "../components/Note";
import { direction, money, percent } from "../lib/format";
import { go, marketPath } from "../lib/router";
import "./Home.css";

export function Home({ me }: { me: Me | null }) {
    const markets = useQuery({ queryKey: ["markets"], queryFn: api.markets.list, refetchInterval: 30_000 });
    const list = markets.data ?? [];
    const tickers = useQueries({
        queries: list.map((m) => ({
            queryKey: ["markets", m.symbol, "ticker"],
            queryFn: () => api.markets.ticker(m.symbol),
            refetchInterval: 5000,
        })),
    });

    // The market with the most trades in 24h goes on the marquee.
    let featured = 0;
    tickers.forEach((t, i) => {
        if ((t.data?.trade_count ?? -1) > (tickers[featured]?.data?.trade_count ?? -1)) featured = i;
    });
    const fm = list[featured];
    const ft = tickers[featured]?.data;

    return (
        <div className="home">
            <section className="hero">
                <div className="hero-copy">
                    <h1>Your next big win is <em>one tap</em> away.</h1>
                    <p className="lede">
                        Live markets, instant fills and a balance that is only ever one deposit from
                        looking better.
                    </p>
                    <div className="hero-cta">
                        {me ? (
                            fm && (
                                <button className="btn btn-go btn-xl bulbs" onClick={() => go(marketPath(fm.symbol))}>
                                    Take a seat at {fm.symbol}
                                </button>
                            )
                        ) : (
                            <a className="btn btn-go btn-xl bulbs" href="/api/v1/auth/login">
                                Start playing, it’s free*
                            </a>
                        )}
                    </div>
                    <p className="fine">
                        *Free to start. Every order you place from here on has a fee, which is on the
                        market page, in smaller type.
                    </p>
                </div>

                {fm && (
                    <button className="marquee board" onClick={() => go(marketPath(fm.symbol))} aria-label={`Open ${fm.symbol}`}>
                        <span className="marquee-name">
                            {fm.symbol} {direction(ft?.change_percent) === "flat" ? "is waiting for you" : "is moving right now"}
                        </span>
                        {ft?.last_price ? (
                            <Reels value={money(ft.last_price, fm.price_decimals)} />
                        ) : (
                            <span className="dim">No trades yet. You could be the first.</span>
                        )}
                        <span className="marquee-meta">
                            <span className={`chip ${direction(ft?.change_percent)}`}>
                                {percent(ft?.change_percent)} today
                            </span>
                            <span className="dim num">{ft?.trade_count ?? 0} trades in the last 24h</span>
                        </span>
                    </button>
                )}
            </section>

            <section aria-labelledby="mk">
                <div className="panel-head">
                    <h2 id="mk" className="sec-title">
                        Tables open now
                    </h2>
                    <span className="fine">Prices refresh every few seconds. Yours are not guaranteed.</span>
                </div>
                {markets.isError && <ErrorNote error={markets.error} />}
                {markets.isSuccess && list.length === 0 && (
                    <Empty title="Nothing is open yet">The house hasn’t opened a market. Check back soon.</Empty>
                )}
                {list.length > 0 && (
                    <div className="panel board scroll" style={{ padding: "0.5rem 0.9rem" }}>
                        <table className="table rows">
                            <thead>
                                <tr>
                                    <th>Market</th>
                                    <th className="r">Last price</th>
                                    <th className="r">24h change</th>
                                    <th className="r">24h high</th>
                                    <th className="r">24h low</th>
                                    <th className="r">24h volume</th>
                                    <th>Status</th>
                                </tr>
                            </thead>
                            <tbody>
                                {list.map((m, i) => {
                                    const t = tickers[i]?.data;
                                    return (
                                        <tr key={m.symbol} className="link" onClick={() => go(marketPath(m.symbol))}>
                                            <td>
                                                <a href={`#${marketPath(m.symbol)}`} className="mk-link" onClick={(e) => e.stopPropagation()}>
                                                    {m.symbol}
                                                </a>
                                            </td>
                                            <td data-label="Last price" className="r">{money(t?.last_price, m.price_decimals)}</td>
                                            <td data-label="24h change" className={`r ${direction(t?.change_percent)}`}>{percent(t?.change_percent)}</td>
                                            <td data-label="24h high" className="r">{money(t?.high, m.price_decimals)}</td>
                                            <td data-label="24h low" className="r">{money(t?.low, m.price_decimals)}</td>
                                            <td data-label="24h volume" className="r wide">
                                                {t ? `${money(t.quote_volume, 2)} ${m.quote_asset.symbol}` : "–"}
                                            </td>
                                            <td data-label="Status">
                                                <span className={`chip ${m.status === "trading" ? "up" : "down"}`}>
                                                    {m.status === "trading"
                                                        ? "Open"
                                                        : m.status === "cancel_only"
                                                          ? "Cancel only"
                                                          : "Halted"}
                                                </span>
                                            </td>
                                        </tr>
                                    );
                                })}
                            </tbody>
                        </table>
                    </div>
                )}
            </section>
        </div>
    );
}
