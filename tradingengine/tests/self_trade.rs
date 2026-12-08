//! A holder never trades with themself, see "Matching" in `proto/how_to_use.md`: the colliding
//! quantity is skipped on the incoming order and the resting order stays as it is.

mod common;

use common::*;
use proto::event_item::Body;
use proto::{CancelReason, ExecType, OrderStatus, PlaceOrderRequest, Side};
use tradingengine::ids::OrderId;

/// Order `n`, placed by the holder of order `holder`.
fn by(holder: u128, n: u128, side: Side, price: u128, quantity: u128) -> PlaceOrderRequest {
    let mut request = limit(n, side, price, quantity);
    request.account_holder = Some(owner(holder).into());
    request
}

fn remaining(engine: &tradingengine::engine::Engine, n: u128) -> u128 {
    let order = engine
        .market("BTC-USD")
        .unwrap()
        .book()
        .get_by_id(OrderId::new(n))
        .unwrap();
    order.qty_remaining().minor_units()
}

#[test]
fn an_order_that_only_meets_its_own_is_cancelled() {
    let mut engine = engine();
    place(&mut engine, by(1, 1, Side::Sell, 100, 5));

    let (response, events) = engine.place_order_with_events(by(1, 2, Side::Buy, 100, 3));

    assert_accepted(&response);
    assert_eq!(response.status(), OrderStatus::Cancelled);
    assert_eq!(response.cancel_reason(), CancelReason::SelfTrade);
    assert_eq!(filled_base(&response), 0);
    assert_eq!(remaining(&engine, 1), 5);
    assert!(!in_book(&engine, 2));

    let reports: Vec<_> = events
        .iter()
        .map(|e| match e.body.as_ref().unwrap() {
            Body::ExecutionReport(r) => (r.exec_type(), r.status(), r.cancel_reason()),
            other => panic!("no trade may happen: {other:?}"),
        })
        .collect();
    assert_eq!(
        reports,
        vec![
            (ExecType::New, OrderStatus::New, CancelReason::Unspecified),
            (
                ExecType::Cancelled,
                OrderStatus::Cancelled,
                CancelReason::SelfTrade
            ),
        ]
    );
}

#[test]
fn own_quantity_is_skipped_and_the_others_still_fill() {
    let mut engine = engine();
    place(&mut engine, by(1, 1, Side::Buy, 300, 4));
    place(&mut engine, by(9, 2, Side::Buy, 200, 3)); // the seller's own
    place(&mut engine, by(3, 3, Side::Buy, 100, 5));

    let (response, events) = engine.place_order_with_events(by(9, 4, Side::Sell, 100, 10));

    // 10 asked: 4 filled, 3 skipped, 3 filled
    assert_eq!(filled_base(&response), 7);
    assert_eq!(response.status(), OrderStatus::Cancelled);
    assert_eq!(response.cancel_reason(), CancelReason::SelfTrade);
    assert!(!in_book(&engine, 1));
    assert_eq!(remaining(&engine, 2), 3);
    assert_eq!(remaining(&engine, 3), 2);
    assert!(!in_book(&engine, 4));
    // the final report comes after every settlement
    match events.last().unwrap().body.as_ref().unwrap() {
        Body::ExecutionReport(r) => assert_eq!(r.exec_type(), ExecType::Cancelled),
        other => panic!("{other:?}"),
    }
}

#[test]
fn another_holder_behind_their_own_order_at_the_same_price_fills() {
    let mut engine = engine();
    place(&mut engine, by(9, 1, Side::Sell, 100, 2)); // the buyer's own, first in line
    place(&mut engine, by(2, 2, Side::Sell, 100, 5));

    let response = engine.place_order(by(9, 3, Side::Buy, 100, 4));

    assert_eq!(filled_base(&response), 2);
    assert_eq!(response.status(), OrderStatus::Cancelled);
    assert_eq!(remaining(&engine, 1), 2);
    assert_eq!(remaining(&engine, 2), 3);
}

#[test]
fn own_orders_that_dont_cross_change_nothing() {
    let mut engine = engine();
    place(&mut engine, by(9, 1, Side::Sell, 200, 5));

    let response = engine.place_order(by(9, 2, Side::Buy, 100, 5));

    assert_eq!(response.status(), OrderStatus::New);
    assert_eq!(response.cancel_reason(), CancelReason::Unspecified);
    assert!(in_book(&engine, 1) && in_book(&engine, 2));
}
