//! Each part of the engine on its own, one group per module: checking a command
//! (`place`, `cancel`), the book (`book`), the money math (`quote`, `fee`), the command
//! cache (`command_cache`), building events (`events`), the protobuf wire format (`wire`)
//! and the state a restart saves and loads (`engine_state`).
//!
//! `benches/engine.rs` times whole commands, which are these parts together. Saving to
//! and loading from Redis are in `benches/e2e.rs`, since they need a Redis.
//!
//! Run with `cargo bench --bench components`, or one part with
//! `cargo bench --bench components -- book/`.

mod support;

use std::collections::HashMap;
use std::hint::black_box;

use criterion::{BatchSize, BenchmarkId, Criterion, Throughput, criterion_group, criterion_main};
use prost::Message;
use proto::engine_command::Body;
use proto::{EngineCommand, ExecType, Id, PlaceOrderResponse, Side, Uint128};
use support::{LOT, MID, Orders, bid_price, engine_with_books, symbol};
use tradingengine::book::Book;
use tradingengine::cancel::parse_cancel_order;
use tradingengine::command_cache::{Answer, Command, CommandCache, DEFAULT_CACHE_CAPACITY};
use tradingengine::engine::Engine;
use tradingengine::engine_state::EngineState;
use tradingengine::events::{execution_report, trade_settlement};
use tradingengine::fee::FeeBps;
use tradingengine::ids::{CommandId, OrderId, TradeId};
use tradingengine::market::MarketInfo;
use tradingengine::place::parse_place_order;
use tradingengine::price::Price;
use tradingengine::quantity::BaseQuantity;
use tradingengine::quote::QuoteScale;

const DEPTHS: [usize; 3] = [1_000, 10_000, 100_000];
const LEVELS: usize = 100;

/// One market's book with `depth` orders, its scale, the market itself, and the ids used
/// to build it.
fn book(depth: usize) -> (Book, QuoteScale, MarketInfo, Orders) {
    let mut orders = Orders::default();
    let (engine, _) = engine_with_books(1, depth, LEVELS, &mut orders);
    let market = engine
        .market(&symbol(0))
        .expect("the market exists")
        .clone();
    (market.book().clone(), market.scale(), market, orders)
}

/// Checking a place and turning it into an order (`place.rs`), and checking a cancel
/// against the markets (`cancel.rs`).
fn parse(c: &mut Criterion) {
    let mut group = c.benchmark_group("parse");
    let mut orders = Orders::default();
    let symbol = symbol(0);

    let (valid, _) = orders.limit(&symbol, Side::Buy, MID, LOT);
    group.bench_function("place_valid", |b| {
        b.iter_batched(
            || valid.clone(),
            |request| parse_place_order(black_box(request)),
            BatchSize::SmallInput,
        );
    });

    let mut zero_price = valid.clone();
    zero_price.limit_price = Some(Uint128::from(0u128));
    group.bench_function("place_invalid", |b| {
        b.iter_batched(
            || zero_price.clone(),
            |request| {
                let result = parse_place_order(black_box(request));
                assert!(result.is_err());
                result
            },
            BatchSize::SmallInput,
        );
    });

    let (engine, books) = engine_with_books(1, 10_000, LEVELS, &mut orders);
    let mut markets: HashMap<String, MarketInfo> = engine.markets().clone();
    let cancel = orders.cancel(&symbol, books[0][0].order_id);
    group.bench_function("cancel_valid", |b| {
        b.iter(|| {
            let (_, id) = parse_cancel_order(black_box(&cancel), &mut markets).expect("valid");
            id
        });
    });
    group.finish();
}

/// The order book alone (`book.rs`): no command cache, no events, no checks.
fn book_ops(c: &mut Criterion) {
    let mut group = c.benchmark_group("book");
    for depth in DEPTHS {
        let (base, scale, _, mut orders) = book(depth);
        let symbol = symbol(0);

        // a bid that rests at the back of its level. the book is cloned for each one, so
        // it stays at `depth`
        let (request, _) = orders.limit(&symbol, Side::Buy, bid_price(LEVELS / 2, LEVELS), LOT);
        let resting = parse_place_order(request).expect("valid");
        group.bench_with_input(BenchmarkId::new("insert_resting", depth), &depth, |b, _| {
            b.iter_batched_ref(
                || (base.clone(), resting.clone()),
                |(book, order)| book.insert(black_box(order.clone()), scale),
                BatchSize::LargeInput,
            );
        });

        // an order from the middle of the bids
        let ids: Vec<OrderId> = base.bids().map(|order| order.id()).collect();
        group.bench_with_input(BenchmarkId::new("remove", depth), &depth, |b, _| {
            b.iter_batched_ref(
                || base.clone(),
                |book| book.remove(black_box(ids[ids.len() / 2])),
                BatchSize::LargeInput,
            );
        });

        // a sell that fills one bid at the best price
        let (request, _) = orders.limit(&symbol, Side::Sell, bid_price(0, LEVELS), LOT);
        let taker = parse_place_order(request).expect("valid");
        group.bench_with_input(BenchmarkId::new("match_one", depth), &depth, |b, _| {
            b.iter_batched_ref(
                || (base.clone(), taker.clone()),
                |(book, order)| {
                    let execution = book.insert(black_box(order.clone()), scale).expect("ok");
                    assert_eq!(execution.fills().len(), 1);
                    execution
                },
                BatchSize::LargeInput,
            );
        });

        // every order of the book in queue order, as a restart saves it
        group.bench_with_input(BenchmarkId::new("get_orders", depth), &depth, |b, _| {
            b.iter(|| base.get_orders());
        });
    }
    group.finish();
}

/// The quote and fee of a fill (`quote.rs`, `fee.rs`).
fn money(c: &mut Criterion) {
    let mut group = c.benchmark_group("money");
    let scale = QuoteScale::new(2, 8, 2).expect("valid");
    let price = Price::from_minor_units(2_900_000).expect("valid");
    let base = BaseQuantity::from_minor_units(50_000_000);
    group.bench_function("quote_for", |b| {
        b.iter(|| black_box(scale).quote_for(black_box(price), black_box(base)));
    });
    let quote = scale.quote_for(price, base).expect("fits");
    let fee = FeeBps::from_bps(10);
    group.bench_function("fee_on", |b| {
        b.iter(|| black_box(fee).fee_on(black_box(quote)));
    });
    group.finish();
}

/// The cache that answers a command sent again (`command_cache.rs`), full, as it is
/// after the engine has run for a while.
fn command_cache(c: &mut Criterion) {
    let mut group = c.benchmark_group("command_cache");
    let mut orders = Orders::default();
    let symbol = symbol(0);
    let mut cache = CommandCache::with_capacity(DEFAULT_CACHE_CAPACITY);
    let mut first = None;
    for i in 0..DEFAULT_CACHE_CAPACITY {
        let (request, n) = orders.limit(&symbol, Side::Buy, bid_price(i, LEVELS), LOT);
        let command = Command::Place(Box::new(request));
        cache.add_entry(
            CommandId::new(n),
            command.clone(),
            Answer::Place(PlaceOrderResponse::default()),
        );
        first.get_or_insert((CommandId::new(n), command));
    }
    let (hit_id, hit) = first.expect("the cache has entries");
    let (request, miss_n) = orders.limit(&symbol, Side::Buy, MID, LOT);
    let miss = Command::Place(Box::new(request));

    group.bench_function("search_hit", |b| {
        b.iter(|| {
            cache
                .search(black_box(hit_id), black_box(&hit))
                .map(|a| a.is_some())
        });
    });
    group.bench_function("search_miss", |b| {
        b.iter(|| {
            cache
                .search(black_box(CommandId::new(miss_n)), black_box(&miss))
                .map(|a| a.is_some())
        });
    });
    // adding to a full cache also drops its oldest entry
    group.bench_function("add_entry_full", |b| {
        b.iter_batched_ref(
            || {
                let (request, n) = orders.limit(&symbol, Side::Buy, MID, LOT);
                (CommandId::new(n), Command::Place(Box::new(request)))
            },
            |(id, command)| {
                cache.add_entry(
                    *id,
                    command.clone(),
                    Answer::Place(PlaceOrderResponse::default()),
                )
            },
            BatchSize::SmallInput,
        );
    });
    group.finish();
}

/// Building the events of a fill (`events.rs`).
fn events(c: &mut Criterion) {
    let mut group = c.benchmark_group("events");
    let (mut base, scale, _, mut orders) = book(1_000);
    let (request, _) = orders.limit(&symbol(0), Side::Sell, bid_price(0, LEVELS), LOT);
    let taker = parse_place_order(request).expect("valid");
    let execution = base.insert(taker.clone(), scale).expect("ok");
    let fill = execution.fills()[0].clone();
    let fee_account = Id::from(1u128);

    group.bench_function("execution_report", |b| {
        b.iter(|| execution_report(black_box(&taker), ExecType::Trade, Some(TradeId::new(1))));
    });
    group.bench_function("trade_settlement", |b| {
        b.iter(|| trade_settlement(black_box(&fill), TradeId::new(1), fee_account));
    });
    group.finish();
}

/// The protobuf the router and the engine send each other.
fn wire(c: &mut Criterion) {
    let mut group = c.benchmark_group("wire");
    let mut orders = Orders::default();
    let (request, _) = orders.limit(&symbol(0), Side::Buy, MID, LOT);
    let command = EngineCommand {
        body: Some(Body::PlaceOrder(request)),
        reply_to: "task:pending:BENCH0-USD:reply:1".to_string(),
    };
    let bytes = command.encode_to_vec();
    group.bench_function("encode_command", |b| {
        b.iter(|| black_box(&command).encode_to_vec())
    });
    group.bench_function("decode_command", |b| {
        b.iter(|| EngineCommand::decode(black_box(bytes.as_slice())).expect("decodes"));
    });
    group.finish();
}

/// What a restart saves and loads (`engine_state.rs`), for books of each depth: taking it
/// from a running engine, encoding it, decoding it, and building an engine from it.
fn engine_state(c: &mut Criterion) {
    let mut group = c.benchmark_group("engine_state");
    group.sample_size(20);
    for depth in DEPTHS {
        let mut orders = Orders::default();
        let (engine, _) = engine_with_books(1, depth, LEVELS, &mut orders);
        let state = engine.get_engine_state();
        let bytes = state.to_bytes().expect("encodes");

        group.throughput(Throughput::Elements(depth as u64));
        group.bench_with_input(BenchmarkId::new("snapshot", depth), &depth, |b, _| {
            b.iter(|| engine.get_engine_state());
        });
        group.bench_with_input(BenchmarkId::new("to_bytes", depth), &depth, |b, _| {
            b.iter(|| state.to_bytes().expect("encodes"));
        });
        group.bench_with_input(BenchmarkId::new("from_bytes", depth), &depth, |b, _| {
            b.iter(|| EngineState::from_bytes(black_box(&bytes)).expect("decodes"));
        });
        group.bench_with_input(BenchmarkId::new("load", depth), &depth, |b, _| {
            b.iter_batched(
                || state.clone(),
                |state| Engine::new_from_state(state, DEFAULT_CACHE_CAPACITY).expect("loads"),
                BatchSize::LargeInput,
            );
        });
    }
    group.finish();
}

criterion_group!(
    benches,
    parse,
    book_ops,
    money,
    command_cache,
    events,
    wire,
    engine_state
);
criterion_main!(benches);
