//! How long the engine itself takes for each command, in memory: no Redis, no router, no
//! network. `benches/e2e.rs` measures the same commands end to end through Redis.
//!
//! Run with `cargo bench --bench engine`, or one group with
//! `cargo bench --bench engine -- place_resting`.
//!
//! The single-command benchmarks keep the book the same size the whole time: each timed
//! command is undone right after by one that isn't timed (a place by a cancel, a cancel by
//! a place, a sweep by placing the makers again). So `depth` stays the depth that is
//! measured, however many times criterion runs the command.

mod support;

use std::hint::black_box;
use std::time::{Duration, Instant};

use criterion::{BatchSize, BenchmarkId, Criterion, Throughput, criterion_group, criterion_main};
use proto::{CancelReason, Id, OrderStatus, PlaceOrderRequest, RejectReason, Side, Uint128};
use support::{
    LOT, MID, Orders, Resting, Rng, accepted, ask_price, bid_price, engine_with_books, rejected,
    symbol,
};
use tradingengine::engine::Engine;

/// The orders in one market's book, both sides together.
const DEPTHS: [usize; 4] = [0, 1_000, 10_000, 100_000];
/// The price levels on each side of a book.
const LEVELS: usize = 100;

/// Placing an order that doesn't cross, so it rests at the back of its level.
fn place_resting(c: &mut Criterion) {
    let mut group = c.benchmark_group("place_resting");
    for depth in DEPTHS {
        let mut orders = Orders::default();
        let (base, _) = engine_with_books(1, depth, LEVELS, &mut orders);
        let symbol = symbol(0);

        group.bench_with_input(BenchmarkId::from_parameter(depth), &depth, |b, _| {
            b.iter_custom(|iters| {
                let mut engine = base.clone();
                let mut orders = orders.clone();
                let mut rng = Rng::new(1);
                let mut timed = Duration::ZERO;
                for _ in 0..iters {
                    let price = bid_price(rng.below(LEVELS), LEVELS);
                    let (request, order_id) = orders.limit(&symbol, Side::Buy, price, LOT);

                    let start = Instant::now();
                    let response = engine.place_order(black_box(request));
                    timed += start.elapsed();

                    accepted(response.reject_reason());
                    accepted(
                        engine
                            .cancel_order(orders.cancel(&symbol, order_id))
                            .reject_reason(),
                    );
                    engine.take_changes();
                }
                timed
            });
        });
    }
    group.finish();
}

/// Cancelling an order from anywhere in the book.
fn cancel(c: &mut Criterion) {
    let mut group = c.benchmark_group("cancel");
    // an empty book has nothing to cancel
    for depth in DEPTHS.into_iter().filter(|&depth| depth > 0) {
        let mut orders = Orders::default();
        let (base, books) = engine_with_books(1, depth, LEVELS, &mut orders);
        let symbol = symbol(0);

        group.bench_with_input(BenchmarkId::from_parameter(depth), &depth, |b, _| {
            b.iter_custom(|iters| {
                let mut engine = base.clone();
                let mut orders = orders.clone();
                let mut book = books[0].clone();
                let mut rng = Rng::new(2);
                let mut timed = Duration::ZERO;
                for _ in 0..iters {
                    let slot = rng.below(book.len());
                    let Resting {
                        order_id,
                        side,
                        price,
                    } = book[slot];
                    let request = orders.cancel(&symbol, order_id);

                    let start = Instant::now();
                    let response = engine.cancel_order(black_box(request));
                    timed += start.elapsed();

                    accepted(response.reject_reason());
                    // the same order again, at the back of the same level
                    let (request, order_id) = orders.limit(&symbol, side, price, LOT);
                    accepted(engine.place_order(request).reject_reason());
                    book[slot].order_id = order_id;
                    engine.take_changes();
                }
                timed
            });
        });
    }
    group.finish();
}

/// A buy that fills against `crossed` asks, one at each of the `crossed` best levels, in a
/// book that holds 10,000 other orders behind them.
fn sweep(c: &mut Criterion) {
    let mut group = c.benchmark_group("sweep");
    for crossed in [1usize, 10, 100, 1_000] {
        let mut orders = Orders::default();
        let (mut base, _) = engine_with_books(1, 0, LEVELS, &mut orders);
        let symbol = symbol(0);
        let maker_price = |i: usize| MID + 1 + i as u128;
        let place_makers = |engine: &mut Engine, orders: &mut Orders| {
            for i in 0..crossed {
                let (request, _) = orders.limit(&symbol, Side::Sell, maker_price(i), LOT);
                accepted(engine.place_order(request).reject_reason());
            }
        };
        place_makers(&mut base, &mut orders);
        // the rest of the book, past the levels the buy reaches
        for i in 0..10_000usize {
            let (side, price) = if i.is_multiple_of(2) {
                (Side::Buy, bid_price(i / 2, LEVELS))
            } else {
                (Side::Sell, maker_price(crossed + i / 2 % LEVELS))
            };
            let (request, _) = orders.limit(&symbol, side, price, LOT);
            accepted(base.place_order(request).reject_reason());
        }
        base.take_changes();

        group.throughput(Throughput::Elements(crossed as u64));
        group.bench_with_input(BenchmarkId::from_parameter(crossed), &crossed, |b, _| {
            b.iter_custom(|iters| {
                let mut engine = base.clone();
                let mut orders = orders.clone();
                let mut timed = Duration::ZERO;
                for _ in 0..iters {
                    let quantity = LOT * crossed as u128;
                    let (request, _) =
                        orders.limit(&symbol, Side::Buy, maker_price(crossed - 1), quantity);

                    let start = Instant::now();
                    let response = engine.place_order(black_box(request));
                    timed += start.elapsed();

                    accepted(response.reject_reason());
                    assert_eq!(
                        response.filled_base_quantity.map(u128::from),
                        Some(quantity),
                        "the buy fills against every maker it crosses"
                    );
                    place_makers(&mut engine, &mut orders);
                    engine.take_changes();
                }
                timed
            });
        });
    }
    group.finish();
}

/// Placing a resting order, taking turns between the engine's markets. The engine keeps its
/// markets in a map, so this should take as long with one market as with many.
fn markets(c: &mut Criterion) {
    let mut group = c.benchmark_group("markets");
    for markets in [1usize, 8, 64] {
        let mut orders = Orders::default();
        let (base, _) = engine_with_books(markets, 1_000, LEVELS, &mut orders);
        let symbols: Vec<String> = (0..markets).map(symbol).collect();

        group.bench_with_input(BenchmarkId::from_parameter(markets), &markets, |b, _| {
            b.iter_custom(|iters| {
                let mut engine = base.clone();
                let mut orders = orders.clone();
                let mut rng = Rng::new(3);
                let mut timed = Duration::ZERO;
                for i in 0..iters {
                    let symbol = &symbols[i as usize % markets];
                    let price = bid_price(rng.below(LEVELS), LEVELS);
                    let (request, order_id) = orders.limit(symbol, Side::Buy, price, LOT);

                    let start = Instant::now();
                    let response = engine.place_order(black_box(request));
                    timed += start.elapsed();

                    accepted(response.reject_reason());
                    accepted(
                        engine
                            .cancel_order(orders.cancel(symbol, order_id))
                            .reject_reason(),
                    );
                    engine.take_changes();
                }
                timed
            });
        });
    }
    group.finish();
}

/// One command of a mixed workload.
#[derive(Clone)]
enum Command {
    Place(Box<PlaceOrderRequest>),
    Cancel(proto::CancelOrderRequest),
}

/// How many commands one run of the mixed workload sends.
const MIXED_COMMANDS: usize = 10_000;
/// The levels nearest the middle, on each side, where the takers fill. The orders that get
/// cancelled rest further out, so a taker never fills an order that is cancelled later and
/// every command is accepted.
const INNER_LEVELS: usize = 10;

/// An engine with `markets` markets, and the [`MIXED_COMMANDS`] commands of a workload for
/// it: 60% places that rest, 25% cancels of resting orders and 15% takers that fill one
/// order at the best price, spread at random over the markets.
fn mixed_workload(markets: usize) -> (Engine, Vec<Command>) {
    let mut orders = Orders::default();
    let mut rng = Rng::new(4);
    let mut engine = Engine::new();
    let symbols: Vec<String> = (0..markets).map(symbol).collect();
    // the orders that may be cancelled, in each market
    let mut cancellable: Vec<Vec<u128>> = vec![Vec::new(); markets];

    // enough near the middle on each side that the takers never use it up
    let inner = MIXED_COMMANDS / markets + 1;
    for (m, symbol) in symbols.iter().enumerate() {
        accepted_market(&mut engine, m);
        for i in 0..inner {
            for (side, price) in [
                (Side::Buy, bid_price(i, INNER_LEVELS)),
                (Side::Sell, ask_price(i, INNER_LEVELS)),
            ] {
                let (request, _) = orders.limit(symbol, side, price, LOT);
                accepted(engine.place_order(request).reject_reason());
            }
        }
        for i in 0..1_000 {
            let (side, price) = outer(&mut rng, i);
            let (request, order_id) = orders.limit(symbol, side, price, LOT);
            accepted(engine.place_order(request).reject_reason());
            cancellable[m].push(order_id);
        }
    }
    engine.take_changes();

    let mut commands = Vec::with_capacity(MIXED_COMMANDS);
    for i in 0..MIXED_COMMANDS {
        let m = rng.below(markets);
        let symbol = &symbols[m];
        let roll = rng.below(100);
        if roll < 60 {
            let (side, price) = outer(&mut rng, i);
            let (request, order_id) = orders.limit(symbol, side, price, LOT);
            cancellable[m].push(order_id);
            commands.push(Command::Place(Box::new(request)));
        } else if roll < 85 && !cancellable[m].is_empty() {
            let slot = rng.below(cancellable[m].len());
            let order_id = cancellable[m].swap_remove(slot);
            commands.push(Command::Cancel(orders.cancel(symbol, order_id)));
        } else {
            // crosses to the farthest inner level, but one lot only fills at the best
            let (side, price) = if rng.below(2) == 0 {
                (Side::Buy, ask_price(INNER_LEVELS - 1, INNER_LEVELS))
            } else {
                (Side::Sell, bid_price(INNER_LEVELS - 1, INNER_LEVELS))
            };
            let (request, _) = orders.limit(symbol, side, price, LOT);
            commands.push(Command::Place(Box::new(request)));
        }
    }
    (engine, commands)
}

/// A side, and a price on it outside the [`INNER_LEVELS`].
fn outer(rng: &mut Rng, i: usize) -> (Side, u128) {
    let level = INNER_LEVELS + rng.below(LEVELS - INNER_LEVELS);
    if i.is_multiple_of(2) {
        (Side::Buy, bid_price(level, LEVELS))
    } else {
        (Side::Sell, ask_price(level, LEVELS))
    }
}

fn accepted_market(engine: &mut Engine, m: usize) {
    let response = engine.set_market(support::market(m));
    assert_eq!(response.reject_detail, "", "the market is set");
}

fn run(engine: &mut Engine, commands: Vec<Command>) {
    for command in commands {
        let reason = match command {
            Command::Place(request) => engine.place_order(*request).reject_reason(),
            Command::Cancel(request) => engine.cancel_order(request).reject_reason(),
        };
        accepted(reason);
    }
    black_box(engine.take_changes());
}

/// Commands per second for a mix of places, cancels and fills across `markets` markets.
fn mixed(c: &mut Criterion) {
    let mut group = c.benchmark_group("mixed");
    group.throughput(Throughput::Elements(MIXED_COMMANDS as u64));
    for markets in [1usize, 8] {
        let (base, commands) = mixed_workload(markets);
        group.bench_with_input(BenchmarkId::from_parameter(markets), &markets, |b, _| {
            b.iter_batched(
                || (base.clone(), commands.clone()),
                |(mut engine, commands)| run(&mut engine, commands),
                BatchSize::LargeInput,
            );
        });
    }
    group.finish();
}

/// The book the [`paths`] run against: 10,000 orders, and in front of the asks at [`MID`]
/// one ask of `holder`'s own and, behind it, one of someone else.
struct PathsBook {
    engine: Engine,
    orders: Orders,
    holder: u128,
    /// orders that were placed and are still in the command cache, to send again
    sent: Vec<PlaceOrderRequest>,
}

fn paths_book() -> PathsBook {
    let mut orders = Orders::default();
    let (mut engine, _) = engine_with_books(1, 10_000, LEVELS, &mut orders);
    let symbol = symbol(0);
    let (own, holder) = orders.limit(&symbol, Side::Sell, MID, LOT);
    accepted(engine.place_order(own).reject_reason());
    let (other, _) = orders.limit(&symbol, Side::Sell, MID, LOT);
    accepted(engine.place_order(other).reject_reason());

    let mut sent = Vec::new();
    for i in 0..1_000 {
        let (request, _) = orders.limit(&symbol, Side::Buy, bid_price(i, LEVELS), LOT);
        accepted(engine.place_order(request.clone()).reject_reason());
        sent.push(request);
    }
    engine.take_changes();
    PathsBook {
        engine,
        orders,
        holder,
        sent,
    }
}

/// Times `command` against a copy of the [`paths_book`], `iters` times. `command` gets the
/// engine, the ids, the book and the iteration, and returns how long the part it timed took.
fn time_path(
    base: &PathsBook,
    iters: u64,
    mut command: impl FnMut(&mut Engine, &mut Orders, &PathsBook, u64) -> Duration,
) -> Duration {
    let mut engine = base.engine.clone();
    let mut orders = base.orders.clone();
    let mut timed = Duration::ZERO;
    for i in 0..iters {
        timed += command(&mut engine, &mut orders, base, i);
        engine.take_changes();
    }
    timed
}

/// Breaks a valid place so that the engine rejects it.
type Spoil = fn(&mut PlaceOrderRequest);

/// The commands that don't simply rest or fill: self-trade, rejects, and commands that
/// were sent before. Each runs against a book of 10,000 orders.
fn paths(c: &mut Criterion) {
    let mut group = c.benchmark_group("paths");
    let base = paths_book();
    let symbol = symbol(0);

    // a buy that only meets its holder's own ask: no fill, cancelled for self-trade.
    // nothing changes in the book, so nothing needs undoing
    group.bench_function("self_trade_only", |b| {
        b.iter_custom(|iters| {
            time_path(&base, iters, |engine, orders, base, _| {
                let (request, _) = orders.limit_as(base.holder, &symbol, Side::Buy, MID, LOT);
                let start = Instant::now();
                let response = engine.place_order(black_box(request));
                let elapsed = start.elapsed();
                accepted(response.reject_reason());
                assert_eq!(response.cancel_reason(), CancelReason::SelfTrade);
                elapsed
            })
        });
    });

    // a buy of two lots: it skips its own ask, fills the other one, and the rest is
    // cancelled for self-trade. the filled ask is placed again, untimed
    group.bench_function("self_trade_after_fill", |b| {
        b.iter_custom(|iters| {
            time_path(&base, iters, |engine, orders, base, _| {
                let (request, _) = orders.limit_as(base.holder, &symbol, Side::Buy, MID, 2 * LOT);
                let start = Instant::now();
                let response = engine.place_order(black_box(request));
                let elapsed = start.elapsed();
                assert_eq!(response.status(), OrderStatus::Cancelled);
                assert_eq!(response.cancel_reason(), CancelReason::SelfTrade);
                assert_eq!(response.filled_base_quantity.map(u128::from), Some(LOT));
                let (again, _) = orders.limit(&symbol, Side::Sell, MID, LOT);
                accepted(engine.place_order(again).reject_reason());
                elapsed
            })
        });
    });

    let place_rejects: [(&str, RejectReason, Spoil); 3] = [
        ("reject_zero_price", RejectReason::BadPrice, |request| {
            request.limit_price = Some(Uint128::from(0u128));
        }),
        (
            "reject_missing_side",
            RejectReason::BadOrderParams,
            |request| {
                request.side = 0;
            },
        ),
        (
            "reject_unknown_market",
            RejectReason::UnknownMarket,
            |request| {
                request.market_symbol = "NOPE-USD".to_string();
            },
        ),
    ];
    for (name, reason, spoil) in place_rejects {
        group.bench_function(name, |b| {
            b.iter_custom(|iters| {
                time_path(&base, iters, |engine, orders, _, i| {
                    let (mut request, _) =
                        orders.limit(&symbol, Side::Buy, bid_price(i as usize, LEVELS), LOT);
                    spoil(&mut request);
                    let start = Instant::now();
                    let response = engine.place_order(black_box(request));
                    let elapsed = start.elapsed();
                    rejected(response.reject_reason(), reason);
                    elapsed
                })
            });
        });
    }

    group.bench_function("cancel_unknown_order", |b| {
        b.iter_custom(|iters| {
            time_path(&base, iters, |engine, orders, _, _| {
                let request = orders.cancel(&symbol, u128::MAX);
                let start = Instant::now();
                let response = engine.cancel_order(black_box(request));
                let elapsed = start.elapsed();
                rejected(response.reject_reason(), RejectReason::UnknownOrder);
                elapsed
            })
        });
    });

    group.bench_function("cancel_not_owner", |b| {
        b.iter_custom(|iters| {
            time_path(&base, iters, |engine, orders, base, _| {
                let mut request = orders.cancel(&symbol, base.holder);
                request.account_holder = Some(Id::from(u128::MAX));
                let start = Instant::now();
                let response = engine.cancel_order(black_box(request));
                let elapsed = start.elapsed();
                rejected(response.reject_reason(), RejectReason::NotOrderOwner);
                elapsed
            })
        });
    });

    // a place sent again, as the backend does when it retries: answered from the cache
    group.bench_function("duplicate_from_cache", |b| {
        b.iter_custom(|iters| {
            time_path(&base, iters, |engine, _, base, i| {
                let request = base.sent[i as usize % base.sent.len()].clone();
                let start = Instant::now();
                let response = engine.place_order(black_box(request));
                let elapsed = start.elapsed();
                accepted(response.reject_reason());
                elapsed
            })
        });
    });

    // a command_id that was used before, with something else in it
    group.bench_function("duplicate_conflict", |b| {
        b.iter_custom(|iters| {
            time_path(&base, iters, |engine, _, base, i| {
                let mut request = base.sent[i as usize % base.sent.len()].clone();
                request.limit_price = Some(Uint128::from(MID - 2 * LEVELS as u128));
                let start = Instant::now();
                let response = engine.place_order(black_box(request));
                let elapsed = start.elapsed();
                rejected(response.reject_reason(), RejectReason::DuplicateCommand);
                elapsed
            })
        });
    });

    group.finish();
}

criterion_group!(benches, place_resting, cancel, sweep, markets, mixed, paths);
criterion_main!(benches);
