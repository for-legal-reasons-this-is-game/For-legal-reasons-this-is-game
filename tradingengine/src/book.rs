use std::collections::{BTreeMap, HashMap, VecDeque};
use std::ops::Bound;

use crate::error::{EngineError, Result};
use crate::ids::OrderId;
use crate::order::Side;
use crate::price::Price;
use crate::quantity::{BaseQuantity, QuoteQuantity};
use crate::quote::QuoteScale;
use crate::resting_order::RestingOrder;

type Level = VecDeque<RestingOrder>; // all the orders at the same price 
type BookSide = BTreeMap<Price, Level>; // a map of one side of the book (sell/by) price is needed for faster access

/// One match between a resting order (maker) and the incoming order (taker).
///
/// `maker` and `taker` are copies of the two orders right after this match, so the
/// events for it can be built later, even if the maker has left the book.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fill {
    pub maker: RestingOrder,
    pub taker: RestingOrder,
    pub price: Price,
    pub quantity: BaseQuantity,
    pub quote: QuoteQuantity,
}

/// The result returned after an order is matched against the [`Book`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Execution {
    fills: Vec<Fill>, // all the resting orders that were filled because of the new order
    resting: Option<OrderId>, // the remainder of the new order NONE if it was filled
    // the new order, cancelled, when it ran into its own holder's order
    self_trade: Option<RestingOrder>,
}

impl Execution {
    pub fn fills(&self) -> &[Fill] {
        &self.fills
    }

    pub const fn resting_order_id(&self) -> Option<OrderId> {
        self.resting
    }

    /// The incoming order as it ended, if it was cancelled to not trade with its own holder.
    pub const fn self_trade(&self) -> Option<&RestingOrder> {
        self.self_trade.as_ref()
    }

    pub fn total_filled_quantity(&self) -> Result<BaseQuantity> {
        self.fills
            .iter()
            .try_fold(BaseQuantity::ZERO, |total, fill| {
                total.checked_add(fill.quantity)
            })
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Book {
    bids: BookSide, // wants to buy
    asks: BookSide, // wants to sell
    all_orders: HashMap<OrderId, (Side, Price)>,
    // orders are a general index of each order id to prevent double insertion and
    // faster search instead of walking down a whole bookside
}

impl Book {
    pub fn new() -> Self {
        Self::default()
    }

    /// Puts a new incoming order into the book, unless it can be matched against a
    /// price on the opposite side of the book.
    ///
    /// `scale` turns each fill's price and quantity into quote, see [`QuoteScale::quote_for`].
    pub fn insert(&mut self, mut order: RestingOrder, scale: QuoteScale) -> Result<Execution> {
        let id = order.id();
        if self.all_orders.contains_key(&id) {
            return Err(EngineError::DuplicateOrderId);
        }

        let (fills, skipped) = self.match_incoming(&mut order, scale)?;

        // what was skipped never rests: it would sit in the book crossed with the holder's
        // own order, so whatever is left is cancelled
        let mut self_trade = None;
        let resting = if !skipped.is_zero() {
            order.cancel()?;
            self_trade = Some(order);
            None
        } else if order.qty_remaining().is_zero() {
            None
        } else {
            let side = order.side();
            let price = order.price();
            self.all_orders.insert(id, (side, price));
            self.side_mut(side)
                .entry(price)
                .or_default()
                .push_back(order);
            Some(id)
        };

        Ok(Execution {
            fills,
            resting,
            self_trade,
        })
    }

    /// Orders must come in their queue order within each price level, front first.
    /// [`Book::get_orders`] returns them that way, and so does
    /// [`RedisStore::load_engine_state`](crate::redis_store::RedisStore::load_engine_state).
    pub fn load_order(&mut self, order: RestingOrder) -> Result<()> {
        let id = order.id();
        if self.all_orders.contains_key(&id) {
            return Err(EngineError::DuplicateOrderId);
        }

        let side = order.side();
        let price = order.price();
        self.all_orders.insert(id, (side, price));
        self.side_mut(side)
            .entry(price)
            .or_default()
            .push_back(order);

        Ok(())
    }

    pub fn get_orders(&self) -> Vec<RestingOrder> {
        self.bids().chain(self.asks()).cloned().collect()
    }

    /// Tries to match the incoming order against the other side of the book.
    ///
    /// Returns the [`Fill`]s it matched, and how much it skipped because the order in the way
    /// belongs to the same holder. Those resting orders stay as they are.
    fn match_incoming(
        &mut self,
        incoming: &mut RestingOrder,
        scale: QuoteScale,
    ) -> Result<(Vec<Fill>, BaseQuantity)> {
        let taker_side = incoming.side();
        let limit = incoming.price();

        let opposite_side = match taker_side {
            Side::Buy => &mut self.asks,
            Side::Sell => &mut self.bids,
        };
        let orders = &mut self.all_orders;

        let mut fills = Vec::new();
        let mut skipped = BaseQuantity::ZERO;
        // a level can stay behind with the holder's own orders, so go price by price
        let mut visited: Option<Price> = None;

        while incoming.qty_remaining() > skipped {
            let best = match (taker_side, visited) {
                (Side::Buy, None) => opposite_side.keys().next().copied(),
                (Side::Buy, Some(last)) => opposite_side
                    .range((Bound::Excluded(last), Bound::Unbounded))
                    .next()
                    .map(|(price, _)| *price),
                (Side::Sell, None) => opposite_side.keys().next_back().copied(),
                (Side::Sell, Some(last)) => opposite_side
                    .range(..last)
                    .next_back()
                    .map(|(price, _)| *price),
            };
            let Some(price) = best else {
                break;
            };

            let crosses = match taker_side {
                Side::Buy => price <= limit,
                Side::Sell => price >= limit,
            };
            if !crosses {
                break;
            }

            let Some(level) = opposite_side.get_mut(&price) else {
                break;
            };

            visited = Some(price);
            // the orders before this position are the holder's own
            let mut position = 0;

            while incoming.qty_remaining() > skipped {
                let Some(maker) = level.get_mut(position) else {
                    break;
                };

                let wanted = incoming.qty_remaining().checked_sub(skipped)?;
                let quantity = wanted.min(maker.qty_remaining());
                if maker.user_id() == incoming.user_id() {
                    skipped = skipped.checked_add(quantity)?;
                    position += 1;
                    continue;
                }

                let maker_id = maker.id();
                let quote = scale.quote_for(price, quantity)?;

                maker.fill(quantity, quote)?;
                let exhausted = maker.qty_remaining().is_zero();
                incoming.fill(quantity, quote)?;

                // cloning here is for several orders mathcing to the incoming order

                fills.push(Fill {
                    maker: maker.clone(),
                    taker: incoming.clone(),
                    price,
                    quantity,
                    quote,
                });

                if exhausted {
                    level.remove(position);
                    orders.remove(&maker_id);
                }
            }

            if level.is_empty() {
                opposite_side.remove(&price);
            }
        }

        Ok((fills, skipped))
    }

    pub fn remove(&mut self, id: OrderId) -> Result<RestingOrder> {
        let (side, price) = self
            .all_orders
            .remove(&id)
            .ok_or(EngineError::OrderNotFound)?;
        let levels = self.side_mut(side);

        // TODO: what if order was removed from all_orders, and one of
        //  the next checks fail?
        let Some(level) = levels.get_mut(&price) else {
            return Err(EngineError::OrderNotFound);
        };
        let Some(position) = level.iter().position(|resting| resting.id() == id) else {
            return Err(EngineError::OrderNotFound);
        };
        let Some(order) = level.remove(position) else {
            return Err(EngineError::OrderNotFound);
        };

        if level.is_empty() {
            levels.remove(&price);
        }
        Ok(order)
    }

    /// Changes a resting order's quantity and/or price. `None` leaves that value as it was.
    ///
    /// The contract (`proto/how_to_use.md`) decides where the order ends up in the queue:
    /// - Only a lower (or the same) quantity at the same price keeps its place. The order
    ///   asks for less than it queued for, so nobody behind it loses out.
    /// - A higher quantity or a new price goes to the back of the line. A new price can
    ///   also cross the book and match right away, like a new order.
    ///
    /// A rejected modify leaves the book exactly as it was.
    pub fn modify(
        &mut self,
        id: OrderId,
        new_quantity: Option<BaseQuantity>,
        new_price: Option<Price>,
        scale: QuoteScale,
    ) -> Result<Execution> {
        let &(side, price) = self.all_orders.get(&id).ok_or(EngineError::OrderNotFound)?;
        let order = self
            .side_mut(side)
            .get_mut(&price)
            .and_then(|level| level.iter_mut().find(|resting| resting.id() == id))
            .ok_or(EngineError::OrderNotFound)?;

        let same_price = new_price.is_none_or(|new| new == price);
        let not_bigger = new_quantity.is_none_or(|new| new <= order.qty_total());

        if same_price && not_bigger {
            // changed in place, so it keeps its position in the level
            order.modify(new_quantity, None)?;
            return Ok(Execution {
                fills: Vec::new(),
                resting: Some(id),
                self_trade: None,
            });
        }

        // check the change on a copy first so a rejected modify has not
        // already taken the order out of the book
        let mut changed = order.clone();
        changed.modify(new_quantity, new_price)?;

        self.remove(id)?;
        self.insert(changed, scale)
    }

    pub fn get_by_id(&self, id: OrderId) -> Option<&RestingOrder> {
        let &(side, price) = self.all_orders.get(&id)?;
        self.side(side)
            .get(&price)?
            .iter()
            .find(|resting| resting.id() == id)
    }

    pub fn best_bid(&self) -> Option<Price> {
        self.bids.keys().next_back().copied()
    }

    pub fn best_ask(&self) -> Option<Price> {
        self.asks.keys().next().copied()
    }

    pub fn bids(&self) -> impl Iterator<Item = &RestingOrder> {
        self.bids.values().rev().flat_map(Level::iter)
    }

    pub fn asks(&self) -> impl Iterator<Item = &RestingOrder> {
        self.asks.values().flat_map(Level::iter)
    }

    pub fn len(&self) -> usize {
        self.all_orders.len()
    }

    pub fn is_empty(&self) -> bool {
        self.all_orders.is_empty()
    }

    fn side(&self, side: Side) -> &BookSide {
        match side {
            Side::Buy => &self.bids,
            Side::Sell => &self.asks,
        }
    }

    fn side_mut(&mut self, side: Side) -> &mut BookSide {
        match side {
            Side::Buy => &mut self.bids,
            Side::Sell => &mut self.asks,
        }
    }
}
