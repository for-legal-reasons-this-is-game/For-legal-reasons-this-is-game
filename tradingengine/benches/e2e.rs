//! How long a command takes end to end, the way the engine runs in production: the router
//! pushes it to the engine's Redis list, the engine pops it, runs it, saves what changed in
//! its Redis store, and pushes the answer, and the router reads the answer.
//!
//! The router's part runs in the same process, one command at a time, so this is the
//! latency of one command with nothing queued, not the throughput of a busy engine.
//! `benches/engine.rs` measures the engine alone, so the difference is what Redis costs.
//!
//! It needs a running Redis at `REDIS_URL` (default `redis://127.0.0.1:6379`), and does
//! nothing without one:
//!
//! ```sh
//! docker run --rm -d -p 6379:6379 --name bench-redis redis:7-alpine
//! cargo bench --bench e2e
//! ```
//!
//! Each benchmark has a `store` and a `no_store` version. `no_store` runs the engine without
//! saving its state, so the two together show how much of a command is the save.

mod support;

use std::time::{Duration, Instant};

use criterion::{BenchmarkId, Criterion, criterion_group, criterion_main};
use prost::Message;
use proto::engine_command::Body;
use proto::{CancelOrderResponse, EngineCommand, PlaceOrderResponse, Side};
use redis::AsyncCommands;
use redis::aio::ConnectionManager;
use support::{LOT, Orders, Rng, accepted, bid_price, engine_with_books_and_changes, symbol};
use tokio::runtime::Runtime;
use tradingengine::redis_store::RedisStore;
use tradingengine::router_consumer::RouterConsumer;

const DEPTHS: [usize; 2] = [0, 10_000];
const LEVELS: usize = 100;

fn redis_url() -> String {
    std::env::var("REDIS_URL").unwrap_or_else(|_| "redis://127.0.0.1:6379".to_string())
}

/// The router's part: it pushes commands to one engine's list and reads the answers.
struct Router {
    connection: ConnectionManager,
    commands_key: String,
    reply_to: String,
}

impl Router {
    async fn new(instance: &str) -> redis::RedisResult<Router> {
        let client = redis::Client::open(redis_url())?;
        let mut connection = ConnectionManager::new(client).await?;
        let commands_key = format!("task:pending:{instance}");
        let reply_to = format!("{commands_key}:reply");
        let _: () = connection.del(&[&commands_key, &reply_to]).await?;
        Ok(Router {
            connection,
            commands_key,
            reply_to,
        })
    }

    /// Sends `body` and returns how long the engine took to answer, and the answer.
    async fn round_trip(
        &mut self,
        consumer: &mut RouterConsumer,
        body: Body,
    ) -> (Duration, Vec<u8>) {
        let command = EngineCommand {
            body: Some(body),
            reply_to: self.reply_to.clone(),
        }
        .encode_to_vec();

        let start = Instant::now();
        let _: usize = self
            .connection
            .rpush(&self.commands_key, command)
            .await
            .expect("rpush");
        consumer.handle_next().await.expect("the engine handles it");
        let answer: Option<Vec<u8>> = self
            .connection
            .lpop(&self.reply_to, None)
            .await
            .expect("lpop");
        let elapsed = start.elapsed();

        (elapsed, answer.expect("the engine answered"))
    }
}

/// One engine for a benchmark, with `depth` orders in its book, and the router in front of
/// it. With `store` the book is saved in Redis first, as a running engine would have it.
struct Setup {
    router: Router,
    consumer: RouterConsumer,
    store: Option<RedisStore>,
    orders: Orders,
    books: Vec<Vec<support::Resting>>,
}

impl Setup {
    async fn new(name: &str, depth: usize, store: bool) -> redis::RedisResult<Setup> {
        let instance = format!(
            "bench-{name}-{depth}-{}",
            if store { "store" } else { "no-store" }
        );
        let mut orders = Orders::default();
        let (engine, books, changes) = engine_with_books_and_changes(1, depth, LEVELS, &mut orders);

        let engine_store = if store {
            let mut engine_store = RedisStore::connect(&redis_url(), &instance).await?;
            engine_store.clear().await?;
            engine_store.save_engine_changes(&changes).await?;
            Some(engine_store)
        } else {
            None
        };
        let router = Router::new(&instance).await?;
        let consumer = RouterConsumer::new(engine, engine_store, &redis_url(), &instance).await?;
        // a second connection, only to delete what the benchmark saved when it's done
        let store = if store {
            Some(RedisStore::connect(&redis_url(), &instance).await?)
        } else {
            None
        };
        Ok(Setup {
            router,
            consumer,
            store,
            orders,
            books,
        })
    }

    async fn place(&mut self, side: Side, price: u128) -> (Duration, u128) {
        let (request, order_id) = self.orders.limit(&symbol(0), side, price, LOT);
        let (elapsed, answer) = self
            .router
            .round_trip(&mut self.consumer, Body::PlaceOrder(request))
            .await;
        let response = PlaceOrderResponse::decode(answer.as_slice()).expect("it decodes");
        accepted(response.reject_reason());
        (elapsed, order_id)
    }

    async fn cancel(&mut self, order_id: u128) -> Duration {
        let request = self.orders.cancel(&symbol(0), order_id);
        let (elapsed, answer) = self
            .router
            .round_trip(&mut self.consumer, Body::CancelOrder(request))
            .await;
        let response = CancelOrderResponse::decode(answer.as_slice()).expect("it decodes");
        accepted(response.reject_reason());
        elapsed
    }

    async fn finish(mut self) {
        self.consumer.disconnect().await.expect("disconnect");
        if let Some(store) = &mut self.store {
            store.clear().await.expect("clear");
        }
    }
}

/// Whether Redis answers at `REDIS_URL`. Says why the benchmarks are skipped if not.
fn redis_is_up(runtime: &Runtime) -> bool {
    let up = runtime.block_on(async {
        let client = redis::Client::open(redis_url()).ok()?;
        let connect = client.get_multiplexed_async_connection();
        let mut connection = tokio::time::timeout(Duration::from_secs(2), connect)
            .await
            .ok()?
            .ok()?;
        redis::cmd("PING")
            .query_async::<String>(&mut connection)
            .await
            .ok()
    });
    if up.is_none() {
        eprintln!(
            "no Redis at {}, skipping the e2e benchmarks. start one with:\n  \
             docker run --rm -d -p 6379:6379 --name bench-redis redis:7-alpine",
            redis_url()
        );
    }
    up.is_some()
}

/// A place that rests, undone by a cancel that isn't timed.
fn place_resting(c: &mut Criterion) {
    let runtime = Runtime::new().expect("a tokio runtime");
    if !redis_is_up(&runtime) {
        return;
    }
    let mut group = c.benchmark_group("e2e_place_resting");
    for store in [true, false] {
        for depth in DEPTHS {
            let mut setup = runtime
                .block_on(Setup::new("place", depth, store))
                .expect("set up the engine in Redis");
            let id = BenchmarkId::new(if store { "store" } else { "no_store" }, depth);
            group.bench_function(id, |b| {
                b.iter_custom(|iters| {
                    runtime.block_on(async {
                        let mut rng = Rng::new(1);
                        let mut timed = Duration::ZERO;
                        for _ in 0..iters {
                            let price = bid_price(rng.below(LEVELS), LEVELS);
                            let (elapsed, order_id) = setup.place(Side::Buy, price).await;
                            timed += elapsed;
                            setup.cancel(order_id).await;
                        }
                        timed
                    })
                });
            });
            runtime.block_on(setup.finish());
        }
    }
    group.finish();
}

/// A cancel of an order anywhere in the book, undone by a place that isn't timed.
fn cancel(c: &mut Criterion) {
    let runtime = Runtime::new().expect("a tokio runtime");
    if !redis_is_up(&runtime) {
        return;
    }
    let mut group = c.benchmark_group("e2e_cancel");
    for store in [true, false] {
        for depth in DEPTHS.into_iter().filter(|&depth| depth > 0) {
            let mut setup = runtime
                .block_on(Setup::new("cancel", depth, store))
                .expect("set up the engine in Redis");
            let id = BenchmarkId::new(if store { "store" } else { "no_store" }, depth);
            group.bench_function(id, |b| {
                b.iter_custom(|iters| {
                    runtime.block_on(async {
                        let mut rng = Rng::new(2);
                        let mut timed = Duration::ZERO;
                        for _ in 0..iters {
                            let slot = rng.below(setup.books[0].len());
                            let resting = setup.books[0][slot];
                            timed += setup.cancel(resting.order_id).await;
                            let (_, order_id) = setup.place(resting.side, resting.price).await;
                            setup.books[0][slot].order_id = order_id;
                        }
                        timed
                    })
                });
            });
            runtime.block_on(setup.finish());
        }
    }
    group.finish();
}

/// The Redis store alone (`redis_store.rs`): saving what one command changed, and loading
/// a whole engine as a restart does.
fn store(c: &mut Criterion) {
    let runtime = Runtime::new().expect("a tokio runtime");
    if !redis_is_up(&runtime) {
        return;
    }
    let mut group = c.benchmark_group("e2e_store");
    for depth in DEPTHS {
        let instance = format!("bench-store-{depth}");
        let mut orders = Orders::default();
        let (mut engine, _, changes) = engine_with_books_and_changes(1, depth, LEVELS, &mut orders);
        let mut store = runtime
            .block_on(async {
                let mut store = RedisStore::connect(&redis_url(), &instance).await?;
                store.clear().await?;
                store.save_engine_changes(&changes).await?;
                Ok::<_, redis::RedisError>(store)
            })
            .expect("save the engine in Redis");

        // first, while the store holds exactly the book of `depth`: saving below adds to it
        group.bench_with_input(BenchmarkId::new("load", depth), &depth, |b, _| {
            b.iter_custom(|iters| {
                runtime.block_on(async {
                    let start = Instant::now();
                    for _ in 0..iters {
                        store.load_engine_state().await.expect("load");
                    }
                    start.elapsed()
                })
            });
        });

        // the changes of one resting place: the order, the cache entry and its event
        let mut rng = Rng::new(3);
        group.bench_with_input(BenchmarkId::new("save_place", depth), &depth, |b, _| {
            b.iter_custom(|iters| {
                runtime.block_on(async {
                    let mut timed = Duration::ZERO;
                    for _ in 0..iters {
                        let price = bid_price(rng.below(LEVELS), LEVELS);
                        let (request, _) = orders.limit(&symbol(0), Side::Buy, price, LOT);
                        accepted(engine.place_order(request).reject_reason());
                        let changes = engine.take_changes();
                        let start = Instant::now();
                        store.save_engine_changes(&changes).await.expect("save");
                        timed += start.elapsed();
                    }
                    timed
                })
            });
        });
        runtime.block_on(store.clear()).expect("clear");
    }
    group.finish();
}

criterion_group! {
    name = benches;
    // every command is a few Redis round trips, so fewer samples keep a run short
    config = Criterion::default().sample_size(30);
    targets = place_resting, cancel, store
}
criterion_main!(benches);
