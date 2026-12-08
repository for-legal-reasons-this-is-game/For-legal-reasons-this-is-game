import { useMemo } from "react";
import { useQuery } from "@tanstack/react-query";
import { api } from "../api";
import type { Me } from "../types/Me";
import { Chart } from "../components/Chart";
import { Reels } from "../components/Reels";
import { Ticket } from "../components/Ticket";
import { Stake } from "../components/Stake";
import { OrdersTable } from "../components/OrdersTable";
import { OrderBook } from "../components/OrderBook";
import { MyTrades } from "../components/MyTrades";
import { Empty, ErrorNote } from "../components/Note";
import { useLiveTrades } from "../lib/liveTrades";
import { direction, money, percent, timeOf, trimDecimals } from "../lib/format";
import "./MarketPage.css";

export function MarketPage({ symbol, me }: { symbol: string; me: Me | null }) {
    const market = useQuery({ queryKey: ["markets", symbol], queryFn: () => api.markets.get(symbol) });
    const ticker = useQuery({
        queryKey: ["markets", symbol, "ticker"],
        queryFn: () => api.markets.ticker(symbol),
        refetchInterval: 5000,
    });
    const live = useLiveTrades(symbol);
    const myOrders = useQuery({
        queryKey: ["users", me?.user_id, "orders", "market", symbol],
        queryFn: () => api.users.orders(me!.user_id, { market: symbol, status: "open", limit: 50, cursor: null }),
        enabled: !!me,
        refetchInterval: 5000,
    });

    // Only the house can read every player's orders on a market.
    const houseOrders = useQuery({
        queryKey: ["markets", symbol, "orders", "open"],
        queryFn: () => api.markets.orders(symbol, { status: "open", limit: 100, cursor: null }),
        enabled: me?.role === "admin",
        refetchInterval: 5000,
    });

    const ticks = useMemo(() => live.trades.map((t) => ({ price: t.price, time: t.engine_time })), [live.trades]);

    if (market.isError) return <ErrorNote error={market.error} overrides={{ 404: `There is no market called ${symbol}.` }} />;
    if (!market.data) return <p className="dim">Setting up the table…</p>;
    const m = market.data;
    const t = ticker.data;
    const last = live.trades[0]?.price ?? t?.last_price ?? null;
    const dec = m.price_decimals;

    return (
        <div className="mp">
            <header className="mp-head">
                <div>
                    <h1 className="mp-title">{m.symbol}</h1>
                    <p className="dim">
                        {m.base_asset.name} priced in {m.quote_asset.name}
                    </p>
                </div>
                <div className="mp-price">
                    {last ? <Reels value={money(last, dec)} /> : <span className="dim">No trades yet</span>}
                    <span className={`chip ${direction(t?.change_percent)}`}>{percent(t?.change_percent)} today</span>
                </div>
                <dl className="mp-stats">
                    <div>
                        <dt>24h high</dt>
                        <dd className="num">{money(t?.high, dec)}</dd>
                    </div>
                    <div>
                        <dt>24h low</dt>
                        <dd className="num">{money(t?.low, dec)}</dd>
                    </div>
                    <div>
                        <dt>24h volume</dt>
                        <dd className="num">
                            {money(t?.base_volume, 2)} {m.base_asset.symbol}
                        </dd>
                    </div>
                    <div>
                        <dt>Trades</dt>
                        <dd className="num">{t?.trade_count ?? "–"}</dd>
                    </div>
                </dl>
            </header>

            <div className="mp-grid">
                <section className="panel board mp-chart" aria-label="Price chart">
                    <Chart ticks={ticks} priceDecimals={dec} />
                    <p className="fine">
                        {live.connected ? "Live." : "Reconnecting to the table…"} Candles are built from the latest trades.
                    </p>
                </section>

                <aside className="mp-side">
                    {me ? (
                        <>
                            <Ticket market={m} me={me} lastPrice={last} />
                            <Stake market={m} me={me} lastPrice={last} />
                        </>
                    ) : (
                        <div className="panel">
                            <h2 style={{ fontFamily: "var(--display)", fontWeight: 800, fontSize: "var(--step-1)", letterSpacing: "-0.03em" }}>
                                Everyone else is already in
                            </h2>
                            <p className="dim" style={{ margin: "0.6rem 0 1.2rem" }}>
                                Log in to place an order on {m.symbol}.
                            </p>
                            <div style={{ padding: 10 }}>
                                <a className="btn btn-go bulbs" style={{ display: "block", textAlign: "center", textDecoration: "none", padding: "1rem" }} href="/api/v1/auth/login">
                                    Log in to trade
                                </a>
                            </div>
                        </div>
                    )}
                </aside>

                <section className="panel board mp-book" aria-label="Order book">
                    <div className="panel-head">
                        <h2>Order book</h2>
                    </div>
                    <OrderBook market={m} />
                </section>

                <section className="panel board mp-trades" aria-label="Recent trades">
                    <div className="panel-head">
                        <h2>Latest trades</h2>
                    </div>
                    {live.error && <ErrorNote error={live.error} />}
                    {!live.isPending && live.trades.length === 0 && <Empty title="No trades yet">The first order to match starts the chart.</Empty>}
                    {live.trades.length > 0 && (
                        <div className="mp-tradelist scroll">
                            <table className="table">
                                <thead>
                                    <tr>
                                        <th>Time</th>
                                        <th className="r">Price</th>
                                        <th className="r">Size</th>
                                    </tr>
                                </thead>
                                <tbody>
                                    {live.trades.slice(0, 40).map((tr) => (
                                        <tr key={tr.trade_id}>
                                            <td className="dim">{timeOf(tr.engine_time)}</td>
                                            <td className={`r ${tr.taker_side === "buy" ? "up" : "down"}`}>{money(tr.price, dec)}</td>
                                            <td className="r">{trimDecimals(tr.base_quantity, 6)}</td>
                                        </tr>
                                    ))}
                                </tbody>
                            </table>
                        </div>
                    )}
                </section>

                {me?.role === "admin" && (
                    <section className="panel mp-open" aria-label="All open orders">
                        <div className="panel-head">
                            <h2>All open orders (house view)</h2>
                        </div>
                        {houseOrders.isError && <ErrorNote error={houseOrders.error} />}
                        {houseOrders.isSuccess && houseOrders.data.items.length === 0 && (
                            <Empty title="The book is empty">No one has an open order on this market.</Empty>
                        )}
                        {houseOrders.isSuccess && houseOrders.data.items.length > 0 && (
                            <OrdersTable orders={houseOrders.data.items} userId={me.user_id} showMarket={false} />
                        )}
                        {houseOrders.data?.next_cursor && <p className="fine">Showing the newest 100.</p>}
                    </section>
                )}

                {me && (
                    <section className="panel mp-open" aria-label="Your open orders">
                        <div className="panel-head">
                            <h2>Your open orders</h2>
                        </div>
                        {myOrders.isError && <ErrorNote error={myOrders.error} />}
                        {myOrders.isSuccess && myOrders.data.items.length === 0 && (
                            <Empty title="No open orders">Nothing waiting on this market.</Empty>
                        )}
                        {myOrders.isSuccess && myOrders.data.items.length > 0 && (
                            <OrdersTable orders={myOrders.data.items} userId={me.user_id} showMarket={false} />
                        )}
                    </section>
                )}

                {me && (
                    <section className="panel mp-open" aria-label="Your trades">
                        <div className="panel-head">
                            <h2>Your trades</h2>
                        </div>
                        <MyTrades userId={me.user_id} market={m.symbol} />
                    </section>
                )}
            </div>
        </div>
    );
}
