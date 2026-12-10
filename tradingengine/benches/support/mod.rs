//! What both benchmarks share: markets, orders and books of a chosen size.
//!
//! The tests' helpers in `tests/common` give every order ids from one small number, and the
//! ids of a place and a cancel collide past a few thousand orders. A benchmark makes far more,
//! so it has its own: every command gets the next number from a [`Orders`] counter, and no two
//! commands or orders ever share an id.
#![allow(dead_code)]

use proto::place_order_request::Amount;
use proto::{
    CancelOrderRequest, Id, Market, OrderType, PlaceOrderRequest, RejectReason, SetMarketRequest,
    Side, TimeInForce, Uint128,
};
use tradingengine::engine::{Change, Engine};

/// The middle of every book, in cents: $10,000. Bids rest below it and asks above it, so the
/// orders that build a book never cross.
pub const MID: u128 = 1_000_000;
/// 0.01 BTC in satoshis, the size of every order in a book.
pub const LOT: u128 = 1_000_000;

/// The symbol of market `i`.
pub fn symbol(i: usize) -> String {
    format!("BENCH{i}-USD")
}

/// Market `i`, in satoshis and cents like the tests' BTC-USD.
pub fn market(i: usize) -> SetMarketRequest {
    SetMarketRequest {
        market: Some(Market {
            symbol: symbol(i),
            base_decimals: 8,
            quote_decimals: 2,
            price_decimals: 2,
            fee_account: Some(Id::from(1u128)),
        }),
    }
}

/// Hands out the ids of commands, orders and holders. Every order has a holder of its own,
/// so no order is ever cancelled for self-trade.
#[derive(Debug, Clone, Default)]
pub struct Orders {
    next: u128,
}

impl Orders {
    fn next(&mut self) -> u128 {
        self.next += 1;
        self.next
    }

    /// A GTC limit order. Returns the request and its order id.
    pub fn limit(
        &mut self,
        symbol: &str,
        side: Side,
        price: u128,
        base_quantity: u128,
    ) -> (PlaceOrderRequest, u128) {
        let n = self.next();
        let mut request = PlaceOrderRequest {
            command_id: Some(Id::from(n)),
            order_id: Some(Id::from(n)),
            market_symbol: symbol.to_string(),
            account_holder: Some(Id::from(n)),
            base_account: Some(Id::from(n)),
            quote_account: Some(Id::from(n)),
            amount: Some(Amount::BaseQuantity(Uint128::from(base_quantity))),
            limit_price: Some(Uint128::from(price)),
            maker_fee_bps: 5,
            taker_fee_bps: 10,
            ..PlaceOrderRequest::default()
        };
        request.set_side(side);
        request.set_type(OrderType::Limit);
        request.set_time_in_force(TimeInForce::Gtc);
        (request, n)
    }

    /// Like [`Orders::limit`], placed by `holder`: the holder of the order [`Orders::limit`]
    /// returned as `holder`. Two orders of one holder that cross are a self-trade.
    pub fn limit_as(
        &mut self,
        holder: u128,
        symbol: &str,
        side: Side,
        price: u128,
        base_quantity: u128,
    ) -> (PlaceOrderRequest, u128) {
        let (mut request, order_id) = self.limit(symbol, side, price, base_quantity);
        request.account_holder = Some(Id::from(holder));
        (request, order_id)
    }

    /// A cancel of `order_id`, which [`Orders::limit`] made, by its holder.
    pub fn cancel(&mut self, symbol: &str, order_id: u128) -> CancelOrderRequest {
        CancelOrderRequest {
            command_id: Some(Id::from(self.next())),
            order_id: Some(Id::from(order_id)),
            account_holder: Some(Id::from(order_id)),
            market_symbol: symbol.to_string(),
        }
    }
}

/// The price of the `i`th bid of a book with `levels` levels on each side: the bids fill
/// the levels just below [`MID`] in turn.
pub fn bid_price(i: usize, levels: usize) -> u128 {
    MID - 1 - (i % levels) as u128
}

/// Like [`bid_price`], above [`MID`] for the asks.
pub fn ask_price(i: usize, levels: usize) -> u128 {
    MID + 1 + (i % levels) as u128
}

/// An order resting in a book that [`engine_with_books`] built.
#[derive(Debug, Clone, Copy)]
pub struct Resting {
    pub order_id: u128,
    pub side: Side,
    pub price: u128,
}

/// An engine with `markets` markets. Each book holds `depth` orders of one [`LOT`] spread
/// over `levels` price levels on each side, half bids and half asks. Returns the engine and
/// the orders resting in each market's book.
///
/// The changes of building it are taken already, so a benchmark only sees its own. See
/// [`engine_with_books_and_changes`] to save them.
pub fn engine_with_books(
    markets: usize,
    depth: usize,
    levels: usize,
    orders: &mut Orders,
) -> (Engine, Vec<Vec<Resting>>) {
    let (engine, books, _) = engine_with_books_and_changes(markets, depth, levels, orders);
    (engine, books)
}

/// Like [`engine_with_books`], and also returns the changes of building it, for a store
/// to save.
pub fn engine_with_books_and_changes(
    markets: usize,
    depth: usize,
    levels: usize,
    orders: &mut Orders,
) -> (Engine, Vec<Vec<Resting>>, Vec<Change>) {
    let mut engine = Engine::new();
    let mut books = Vec::with_capacity(markets);
    for m in 0..markets {
        let response = engine.set_market(market(m));
        assert_eq!(response.reject_detail, "", "the market is set");
        let symbol = symbol(m);
        let mut book = Vec::with_capacity(depth);
        for i in 0..depth {
            let (side, price) = if i.is_multiple_of(2) {
                (Side::Buy, bid_price(i / 2, levels))
            } else {
                (Side::Sell, ask_price(i / 2, levels))
            };
            let (request, order_id) = orders.limit(&symbol, side, price, LOT);
            accepted(engine.place_order(request).reject_reason());
            book.push(Resting {
                order_id,
                side,
                price,
            });
        }
        books.push(book);
    }
    let changes = engine.take_changes();
    (engine, books, changes)
}

/// Checks that a command went through. A benchmark that timed rejects instead would measure
/// the wrong thing without saying so.
pub fn accepted(reason: RejectReason) {
    assert_eq!(
        reason,
        RejectReason::Unspecified,
        "the command was rejected"
    );
}

/// Checks that a command was rejected with `reason`, for the benchmarks that time rejects.
pub fn rejected(got: RejectReason, reason: RejectReason) {
    assert_eq!(got, reason, "the command was rejected for another reason");
}

/// A small, fixed random number generator (xorshift), so every run sends the same commands
/// without a dependency for it.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Rng(seed.max(1))
    }

    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    /// A number in `0..n`.
    pub fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}
