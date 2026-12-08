//! The quests, when one is done, and who may be offered it. Nothing here does I/O.

use std::collections::HashSet;

use rust_decimal::Decimal;

use crate::domain::{OrderStatus, Side};

pub struct Quest {
    pub key: &'static str,
    pub title: &'static str,
    pub reward_eur: u32,
}

/// An order the player placed while the quest ran, and that the engine answered.
pub struct OrderFact {
    pub base: String,
    pub side: Side,
    pub status: OrderStatus,
    pub user_cancelled: bool,
    /// How much of it traded, in EUR.
    pub filled_eur: Decimal,
}

/// A market that is trading and priced in EUR, as one player sees it.
pub struct MarketView {
    pub base: String,
    /// Someone else is selling.
    pub has_asks: bool,
    /// Someone else is buying.
    pub has_bids: bool,
    /// What the player holds of the base asset, valued in EUR.
    pub held_eur: Decimal,
    /// The smallest order the market takes, valued in EUR.
    pub min_order_eur: Decimal,
}

pub struct PlayerView {
    pub has_eur_wallet: bool,
    pub free_eur: Decimal,
    /// There is an enabled asset the player has no wallet for.
    pub unopened_asset: bool,
    pub markets: Vec<MarketView>,
}

const fn quest(key: &'static str, title: &'static str, reward_eur: u32) -> Quest {
    Quest {
        key,
        title,
        reward_eur,
    }
}

pub const QUESTS: [Quest; 25] = [
    quest(
        "open_wallet",
        "Open a wallet for an asset you don't have",
        2,
    ),
    quest("place_buy", "Place a buy order", 2),
    quest("place_sell", "Place a sell order", 2),
    quest("cancel_one", "Place an order and cancel it", 2),
    quest("buy_any", "Buy anything", 2),
    quest("sell_any", "Sell anything", 2),
    quest("buy_doge", "Buy Dogecoin", 2),
    quest("buy_stock", "Buy any stock", 2),
    quest("buy_crypto", "Buy any crypto", 2),
    quest("buy_btc", "Buy Bitcoin", 3),
    quest("buy_eth", "Buy Ether", 3),
    quest("buy_aapl", "Buy Apple", 3),
    quest("buy_nvda", "Buy Nvidia", 3),
    quest("buy_20", "Buy at least 20 EUR worth", 3),
    quest("buy_two_markets", "Buy in two different markets", 3),
    quest("three_orders", "Place three orders", 3),
    quest("cancel_two", "Place two orders and cancel both", 3),
    quest("buy_50", "Buy at least 50 EUR worth", 4),
    quest("sell_20", "Sell at least 20 EUR worth", 4),
    quest("buy_three_markets", "Buy in three different markets", 4),
    quest("stock_and_crypto", "Buy a stock and a crypto", 4),
    quest("round_trip", "Buy and sell the same asset", 4),
    quest(
        "buy_then_offer",
        "Buy something, then place a sell order for it",
        4,
    ),
    quest("grand_tour", "Buy two stocks and two cryptos", 5),
    quest(
        "trade_100",
        "Trade at least 100 EUR in total, buys and sells",
        5,
    ),
];

// the assets of seed/prices.json
const STOCKS: [&str; 10] = [
    "AAPL", "NVDA", "GOOGL", "MSFT", "AMZN", "TSM", "META", "AVGO", "BRK.B", "LLY",
];
const CRYPTOS: [&str; 10] = [
    "BTC", "ETH", "XRP", "BNB", "SOL", "DOGE", "ADA", "TRX", "LINK", "AVAX",
];

fn is_stock(base: &str) -> bool {
    STOCKS.contains(&base)
}

fn is_crypto(base: &str) -> bool {
    CRYPTOS.contains(&base)
}

pub fn find(key: &str) -> Option<&'static Quest> {
    QUESTS.iter().find(|q| q.key == key)
}

/// Whether the quest's task was carried out. `orders` are oldest first.
///
/// "Buying" and "selling" mean the order traded, at least partly.
pub fn is_done(key: &str, orders: &[OrderFact], opened_wallet: bool) -> bool {
    let traded = |side: Side| {
        orders
            .iter()
            .filter(move |o| o.side == side && o.filled_eur > Decimal::ZERO)
    };
    let bought = |base: &str| traded(Side::Buy).any(|o| o.base == base);
    let total = |side: Side| traded(side).map(|o| o.filled_eur).sum::<Decimal>();
    // how many different assets were bought that pass `wanted`
    let kinds = |wanted: fn(&str) -> bool| {
        traded(Side::Buy)
            .map(|o| o.base.as_str())
            .filter(|b| wanted(b))
            .collect::<HashSet<_>>()
            .len()
    };
    let placed = |side: Side| orders.iter().any(|o| o.side == side);
    let cancelled = || orders.iter().filter(|o| o.user_cancelled).count();
    let eur = |n: u32| Decimal::from(n);

    match key {
        "open_wallet" => opened_wallet,
        "place_buy" => placed(Side::Buy),
        "place_sell" => placed(Side::Sell),
        "cancel_one" => cancelled() >= 1,
        "buy_any" => kinds(|_| true) >= 1,
        "sell_any" => traded(Side::Sell).next().is_some(),
        "buy_doge" => bought("DOGE"),
        "buy_stock" => kinds(is_stock) >= 1,
        "buy_crypto" => kinds(is_crypto) >= 1,
        "buy_btc" => bought("BTC"),
        "buy_eth" => bought("ETH"),
        "buy_aapl" => bought("AAPL"),
        "buy_nvda" => bought("NVDA"),
        "buy_20" => total(Side::Buy) >= eur(20),
        "buy_two_markets" => kinds(|_| true) >= 2,
        "three_orders" => orders.len() >= 3,
        "cancel_two" => cancelled() >= 2,
        "buy_50" => total(Side::Buy) >= eur(50),
        "sell_20" => total(Side::Sell) >= eur(20),
        "buy_three_markets" => kinds(|_| true) >= 3,
        "stock_and_crypto" => kinds(is_stock) >= 1 && kinds(is_crypto) >= 1,
        "round_trip" => traded(Side::Sell).any(|o| bought(&o.base)),
        "buy_then_offer" => orders.iter().enumerate().any(|(i, buy)| {
            buy.side == Side::Buy
                && buy.filled_eur > Decimal::ZERO
                && orders[i + 1..]
                    .iter()
                    .any(|o| o.side == Side::Sell && o.base == buy.base)
        }),
        "grand_tour" => kinds(is_stock) >= 2 && kinds(is_crypto) >= 2,
        "trade_100" => total(Side::Buy) + total(Side::Sell) >= eur(100),
        _ => false,
    }
}

/// Whether the player could carry out the quest right now.
///
/// The EUR amounts leave room above what the task itself needs (minimum order sizes, fees).
pub fn can_offer(key: &str, view: &PlayerView) -> bool {
    if key == "open_wallet" {
        return view.unopened_asset;
    }
    // without a EUR wallet there is nothing to trade with, and nowhere to be paid
    if !view.has_eur_wallet {
        return false;
    }
    let has = |eur: u32| view.free_eur >= Decimal::from(eur);
    let any = |wanted: &dyn Fn(&MarketView) -> bool| view.markets.iter().any(wanted);
    // the player can pay for the smallest order of this market
    let affords = |m: &MarketView| m.min_order_eur <= view.free_eur;
    // markets where someone is selling an asset that passes `wanted`
    let on_sale = |wanted: fn(&str) -> bool| {
        view.markets
            .iter()
            .filter(|m| m.has_asks && affords(m) && wanted(&m.base))
            .count()
    };
    let buy = |base: &str| has(10) && any(&|m| m.has_asks && affords(m) && m.base == base);
    let both_sides = || any(&|m| m.has_asks && m.has_bids && affords(m));
    // enough of the asset for the market to take a sell order
    let holds = |m: &MarketView| m.held_eur >= m.min_order_eur.max(Decimal::TWO);

    match key {
        "place_buy" | "cancel_one" => has(2) && any(&|m| affords(m)),
        "place_sell" => any(&|m| holds(m)),
        "buy_any" => has(2) && on_sale(|_| true) >= 1,
        "sell_any" => any(&|m| m.has_bids && holds(m)),
        "buy_doge" => buy("DOGE"),
        "buy_stock" => has(10) && on_sale(is_stock) >= 1,
        "buy_crypto" => has(10) && on_sale(is_crypto) >= 1,
        "buy_btc" => buy("BTC"),
        "buy_eth" => buy("ETH"),
        "buy_aapl" => buy("AAPL"),
        "buy_nvda" => buy("NVDA"),
        "buy_20" => has(25) && on_sale(|_| true) >= 1,
        "buy_two_markets" => has(20) && on_sale(|_| true) >= 2,
        "three_orders" | "cancel_two" => has(10) && any(&|m| affords(m)),
        "buy_50" => has(55) && on_sale(|_| true) >= 1,
        "sell_20" => {
            view.markets
                .iter()
                .filter(|m| m.has_bids && m.held_eur >= m.min_order_eur)
                .map(|m| m.held_eur)
                .sum::<Decimal>()
                >= Decimal::from(25)
        }
        "buy_three_markets" => has(30) && on_sale(|_| true) >= 3,
        "stock_and_crypto" => has(20) && on_sale(is_stock) >= 1 && on_sale(is_crypto) >= 1,
        "round_trip" => has(10) && both_sides(),
        "buy_then_offer" => has(10) && on_sale(|_| true) >= 1,
        "grand_tour" => has(40) && on_sale(is_stock) >= 2 && on_sale(is_crypto) >= 2,
        "trade_100" => has(60) && both_sides(),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn order(base: &str, side: Side, status: OrderStatus, eur: &str) -> OrderFact {
        OrderFact {
            base: base.into(),
            side,
            status,
            user_cancelled: false,
            filled_eur: eur.parse().unwrap(),
        }
    }
    fn bought(base: &str, eur: &str) -> OrderFact {
        order(base, Side::Buy, OrderStatus::Filled, eur)
    }
    fn sold(base: &str, eur: &str) -> OrderFact {
        order(base, Side::Sell, OrderStatus::Filled, eur)
    }
    fn open_buy(base: &str) -> OrderFact {
        order(base, Side::Buy, OrderStatus::New, "0")
    }
    fn open_sell(base: &str) -> OrderFact {
        order(base, Side::Sell, OrderStatus::New, "0")
    }
    fn cancelled(base: &str) -> OrderFact {
        OrderFact {
            user_cancelled: true,
            ..order(base, Side::Buy, OrderStatus::Cancelled, "0")
        }
    }

    #[test]
    fn catalog_has_25_unique_keys_paying_2_to_5() {
        assert_eq!(QUESTS.len(), 25);
        let keys: HashSet<_> = QUESTS.iter().map(|q| q.key).collect();
        assert_eq!(keys.len(), 25);
        assert!(QUESTS.iter().all(|q| (2..=5).contains(&q.reward_eur)));
        assert_eq!(find("trade_100").map(|q| q.reward_eur), Some(5));
        assert!(find("nope").is_none());
    }

    #[test]
    fn each_quest_is_done_only_by_its_task() {
        // (key, orders that finish it, orders that almost do)
        let cases: Vec<(&str, Vec<OrderFact>, Vec<OrderFact>)> = vec![
            ("place_buy", vec![open_buy("BTC")], vec![open_sell("BTC")]),
            ("place_sell", vec![open_sell("BTC")], vec![open_buy("BTC")]),
            ("cancel_one", vec![cancelled("BTC")], vec![open_buy("BTC")]),
            ("buy_any", vec![bought("ADA", "1")], vec![open_buy("ADA")]),
            ("sell_any", vec![sold("ADA", "1")], vec![open_sell("ADA")]),
            (
                "buy_doge",
                vec![bought("DOGE", "1")],
                vec![bought("BTC", "1")],
            ),
            (
                "buy_stock",
                vec![bought("BRK.B", "1")],
                vec![bought("BTC", "1")],
            ),
            (
                "buy_crypto",
                vec![bought("AVAX", "1")],
                vec![bought("AAPL", "1")],
            ),
            ("buy_btc", vec![bought("BTC", "1")], vec![sold("BTC", "1")]),
            (
                "buy_eth",
                vec![bought("ETH", "1")],
                vec![bought("BTC", "1")],
            ),
            (
                "buy_aapl",
                vec![bought("AAPL", "1")],
                vec![open_buy("AAPL")],
            ),
            (
                "buy_nvda",
                vec![bought("NVDA", "1")],
                vec![bought("AAPL", "1")],
            ),
            (
                "buy_20",
                vec![bought("BTC", "15"), bought("ETH", "5")],
                vec![bought("BTC", "19.99")],
            ),
            (
                "buy_two_markets",
                vec![bought("BTC", "1"), bought("ETH", "1")],
                vec![bought("BTC", "1"), bought("BTC", "1")],
            ),
            (
                "three_orders",
                vec![open_buy("BTC"), open_buy("BTC"), open_sell("BTC")],
                vec![open_buy("BTC"), open_buy("BTC")],
            ),
            (
                "cancel_two",
                vec![cancelled("BTC"), cancelled("ETH")],
                vec![cancelled("BTC"), open_buy("ETH")],
            ),
            (
                "buy_50",
                vec![bought("BTC", "50")],
                vec![bought("BTC", "49.99"), sold("BTC", "10")],
            ),
            (
                "sell_20",
                vec![sold("BTC", "20")],
                vec![sold("BTC", "19.99"), bought("BTC", "30")],
            ),
            (
                "buy_three_markets",
                vec![bought("BTC", "1"), bought("ETH", "1"), bought("ADA", "1")],
                vec![bought("BTC", "1"), bought("ETH", "1")],
            ),
            (
                "stock_and_crypto",
                vec![bought("AAPL", "1"), bought("BTC", "1")],
                vec![bought("AAPL", "1"), bought("NVDA", "1")],
            ),
            (
                "round_trip",
                vec![bought("BTC", "5"), sold("BTC", "5")],
                vec![bought("BTC", "5"), sold("ETH", "5")],
            ),
            (
                "buy_then_offer",
                vec![bought("BTC", "5"), open_sell("BTC")],
                vec![open_sell("BTC"), bought("BTC", "5")],
            ),
            (
                "grand_tour",
                vec![
                    bought("AAPL", "1"),
                    bought("NVDA", "1"),
                    bought("BTC", "1"),
                    bought("ETH", "1"),
                ],
                vec![
                    bought("AAPL", "1"),
                    bought("BTC", "1"),
                    bought("ETH", "1"),
                    bought("ADA", "1"),
                ],
            ),
            (
                "trade_100",
                vec![bought("BTC", "50"), sold("BTC", "50")],
                vec![bought("BTC", "99.99")],
            ),
        ];
        // open_wallet is the one quest that no order finishes
        assert_eq!(cases.len(), 24);
        for (key, done, almost) in cases {
            assert!(is_done(key, &done, false), "{key} should be done");
            assert!(!is_done(key, &almost, false), "{key} should not be done");
            assert!(!is_done(key, &[], true), "{key} needs orders");
        }
        assert!(is_done("open_wallet", &[], true));
        assert!(!is_done("open_wallet", &[bought("BTC", "1")], false));
    }

    fn market(base: &str, held: &str) -> MarketView {
        MarketView {
            base: base.into(),
            has_asks: true,
            has_bids: true,
            held_eur: held.parse().unwrap(),
            min_order_eur: Decimal::ONE,
        }
    }

    fn rich() -> PlayerView {
        PlayerView {
            has_eur_wallet: true,
            free_eur: Decimal::from(500),
            unopened_asset: true,
            markets: ["AAPL", "NVDA", "BTC", "ETH", "DOGE"]
                .iter()
                .map(|b| market(b, "100"))
                .collect(),
        }
    }

    fn offered(view: &PlayerView) -> Vec<&'static str> {
        QUESTS
            .iter()
            .filter(|q| can_offer(q.key, view))
            .map(|q| q.key)
            .collect()
    }

    #[test]
    fn every_quest_is_offered_to_a_rich_player_in_a_full_market() {
        assert_eq!(offered(&rich()).len(), 25);
    }

    #[test]
    fn no_eur_wallet_offers_only_open_wallet() {
        let view = PlayerView {
            has_eur_wallet: false,
            ..rich()
        };
        assert_eq!(offered(&view), vec!["open_wallet"]);
    }

    #[test]
    fn a_broke_player_with_nothing_to_sell_is_only_offered_a_wallet() {
        let mut view = rich();
        view.free_eur = Decimal::ONE;
        view.markets
            .iter_mut()
            .for_each(|m| m.held_eur = Decimal::ZERO);
        assert_eq!(offered(&view), vec!["open_wallet"]);
        view.unopened_asset = false;
        assert!(offered(&view).is_empty());
    }

    #[test]
    fn sell_quests_need_holdings() {
        let mut view = rich();
        view.markets
            .iter_mut()
            .for_each(|m| m.held_eur = Decimal::ZERO);
        let keys = offered(&view);
        for key in ["place_sell", "sell_any", "sell_20"] {
            assert!(!keys.contains(&key), "{key}");
        }
        assert!(keys.contains(&"round_trip"), "it buys first");
    }

    #[test]
    fn buys_need_sellers_and_the_right_markets() {
        let mut view = rich();
        view.markets.iter_mut().for_each(|m| m.has_asks = false);
        let keys = offered(&view);
        for key in [
            "buy_any",
            "buy_btc",
            "round_trip",
            "buy_then_offer",
            "trade_100",
        ] {
            assert!(!keys.contains(&key), "{key}");
        }
        assert!(keys.contains(&"sell_any"));

        let only_btc = PlayerView {
            markets: vec![market("BTC", "0")],
            ..rich()
        };
        let keys = offered(&only_btc);
        for key in [
            "buy_aapl",
            "buy_stock",
            "stock_and_crypto",
            "buy_two_markets",
            "grand_tour",
        ] {
            assert!(!keys.contains(&key), "{key}");
        }
        assert!(keys.contains(&"buy_btc"));
    }

    #[test]
    fn a_holding_under_the_minimum_order_cannot_be_sold() {
        // 3 EUR of Bitcoin, where the smallest order is 4.38 EUR
        let mut view = PlayerView {
            markets: vec![MarketView {
                min_order_eur: "4.38".parse().unwrap(),
                ..market("BTC", "3")
            }],
            ..rich()
        };
        let keys = offered(&view);
        for key in ["place_sell", "sell_any"] {
            assert!(!keys.contains(&key), "{key}");
        }
        // leftovers don't add up to a sale either
        view.markets = (0..10)
            .map(|_| MarketView {
                min_order_eur: "4.38".parse().unwrap(),
                ..market("BTC", "3")
            })
            .collect();
        assert!(!offered(&view).contains(&"sell_20"));
    }

    #[test]
    fn a_market_whose_smallest_order_is_unaffordable_is_not_offered() {
        let view = PlayerView {
            free_eur: "3".parse().unwrap(),
            markets: vec![MarketView {
                min_order_eur: "4.38".parse().unwrap(),
                ..market("BTC", "0")
            }],
            unopened_asset: false,
            ..rich()
        };
        assert!(offered(&view).is_empty(), "{:?}", offered(&view));
    }
}
