import { useQueries, useQuery } from "@tanstack/react-query";
import { api } from "../api";
import type { Me } from "../types/Me";
import { Reels } from "../components/Reels";
import { ErrorNote, Empty } from "../components/Note";
import { direction, money, percent } from "../lib/format";
import { go, marketPath } from "../lib/router";
import "./Home.css";
import { Button } from "../ui/Button";
import { Chip } from "../ui/Chip";
import { Panel, PanelHead } from "../ui/Panel";

// Where the latest price sits between today's low and high.
function Range({ low, high, last }: { low?: string | null; high?: string | null; last?: string | null }) {
    const [l, h, p] = [Number(low), Number(high), Number(last)];
    if (!low || !high || !last || h <= l) return <span className="range empty-range" aria-hidden="true" />;
    const at = Math.min(100, Math.max(0, ((p - l) / (h - l)) * 100));
    return (
        <span className="range" role="img" aria-label={`${Math.round(at)}% of the way from the low to the high`}>
            <i style={{ left: `${at}%` }} />
        </span>
    );
}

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

    // The biggest movers either way, featured one aside.
    const hot = list
        .map((m, i) => ({ m, t: tickers[i]?.data }))
        .filter(({ m, t }) => m !== fm && direction(t?.change_percent) !== "flat")
        .sort((a, b) => Math.abs(Number(b.t?.change_percent)) - Math.abs(Number(a.t?.change_percent)))
        .slice(0, 4);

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
                                <Button variant="go" size="xl" lights onClick={() => go(marketPath(fm.symbol))}>
                                    Take a seat at {fm.symbol}
                                </Button>
                            )
                        ) : (
                            <Button variant="go" size="xl" lights href="/api/v1/auth/login">
                                Start playing, it’s free*
                            </Button>
                        )}
                    </div>
                    <p className="fine">
                        *Free, and it stays that way: the money isn’t real in either direction.
                    </p>
                </div>

                {fm && (
                    <div className="hero-board">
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
                            <Chip tone={direction(ft?.change_percent)}>
                                {percent(ft?.change_percent)} today
                            </Chip>
                            <span className="dim num">{ft?.trade_count ?? 0} trades in the last 24h</span>
                        </span>
                    </button>
                    {hot.length > 0 && (
                        <ul className="hot" aria-label="Hot tables">
                            {hot.map(({ m, t }) => (
                                <li key={m.symbol}>
                                    <a className="board" href={`#${marketPath(m.symbol)}`}>
                                        <span className="hot-sym">{m.symbol}</span>
                                        <span className={`hot-chg ${direction(t?.change_percent)}`}>{percent(t?.change_percent)}</span>
                                        <span className="hot-px">{money(t?.last_price, m.price_decimals)}</span>
                                    </a>
                                </li>
                            ))}
                        </ul>
                    )}
                    </div>
                )}
            </section>

            <section aria-labelledby="mk">
                <PanelHead>
                    <h2 id="mk" className="sec-title">
                        Tables open now
                    </h2>
                    <span className="fine">Prices refresh every few seconds. Yours are not guaranteed.</span>
                </PanelHead>
                {markets.isError && <ErrorNote error={markets.error} />}
                {markets.isSuccess && list.length === 0 && (
                    <Empty title="Nothing is open yet">The house hasn’t opened a market. Check back soon.</Empty>
                )}
                {list.length > 0 && (
                    <Panel board className="scroll px-[0.9rem] py-[0.5rem]">
                        <table className="table rows book-board">
                            <thead>
                                <tr>
                                    <th>Market</th>
                                    <th className="r">Last price</th>
                                    <th className="r">24h change</th>
                                    <th className="r">24h low</th>
                                    <th className="range-h">Where it sits today</th>
                                    <th>24h high</th>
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
                                                <span className="mk-name">{m.base_asset.name}</span>
                                            </td>
                                            <td data-label="Last price" className="r">{money(t?.last_price, m.price_decimals)}</td>
                                            <td data-label="24h change" className="r">
                                                <span className={`odds ${direction(t?.change_percent)}`}>{percent(t?.change_percent)}</span>
                                            </td>
                                            <td data-label="24h low" className="r dim">{money(t?.low, m.price_decimals)}</td>
                                            <td className="range-c">
                                                <Range low={t?.low} high={t?.high} last={t?.last_price} />
                                            </td>
                                            <td data-label="24h high" className="dim">{money(t?.high, m.price_decimals)}</td>
                                            <td data-label="24h volume" className="r wide">
                                                {t ? `${money(t.quote_volume, 2)} ${m.quote_asset.symbol}` : "–"}
                                            </td>
                                            <td data-label="Status">
                                                <Chip tone={m.status === "trading" ? "up" : "down"}>
                                                    {m.status === "trading"
                                                        ? "Open"
                                                        : m.status === "cancel_only"
                                                          ? "Cancel only"
                                                          : "Halted"}
                                                </Chip>
                                            </td>
                                        </tr>
                                    );
                                })}
                            </tbody>
                        </table>
                    </Panel>
                )}
            </section>
        </div>
    );
}
