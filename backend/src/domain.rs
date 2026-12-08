use axum::http::StatusCode;
use cn_tigerbeetle as tb;
use num_derive::{FromPrimitive, ToPrimitive};
use num_traits::{FromPrimitive, ToPrimitive};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use sqlx::FromRow;
// #[derive(TS)] + #[ts(export)] generate TypeScript types for the frontend
// (`cargo test export_bindings` writes them to bindings/)
use ts_rs::TS;
use uuid::Uuid;

#[derive(Serialize, FromRow, TS)]
#[ts(export)]
pub struct User {
    pub user_id: Uuid,
    pub user_name: String,
}

#[derive(Serialize, TS)]
#[ts(export)]
pub struct Position {
    pub account_id: Uuid,
    pub account_status: AccountStatus,
    pub symbol: String,
    pub decimals: i16,
    #[ts(type = "string")]
    pub debits_posted: Decimal,
    #[ts(type = "string")]
    pub credits_posted: Decimal,
    #[ts(type = "string")]
    pub debits_pending: Decimal,
    #[ts(type = "string")]
    pub credits_pending: Decimal,
    #[ts(type = "string")]
    pub net_posted: Decimal, // credits_posted - debits_posted
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, sqlx::Type, TS)]
#[sqlx(type_name = "account_status", rename_all = "lowercase")]
#[serde(rename_all = "lowercase")]
#[ts(export)]
pub enum AccountStatus {
    Active,
    Processing,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, sqlx::Type, TS)]
#[sqlx(type_name = "market_status", rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum MarketStatus {
    Trading,
    CancelOnly,
    Halted,
}

#[derive(Serialize, FromRow, TS)]
#[ts(export)]
pub struct Account {
    pub account_id: Uuid,
    pub account_name: String,
    pub account_ledger_id: i32,
    pub account_code_type: AccountCodeType,
    pub account_status: AccountStatus,
    pub account_user_id: Uuid,
}

#[derive(Serialize, TS)]
#[ts(export)]
pub struct AccountPage {
    pub items: Vec<Account>,
    pub next_cursor: Option<String>, // None means this was the last page
}

#[derive(Debug, Clone, Serialize, FromRow, TS)]
#[ts(export)]
pub struct Ledger {
    pub ledger_id: i32,
    pub symbol: String,
    pub name: String,
    pub decimals: i16,
    pub enabled: bool,
}

#[derive(Debug, sqlx::FromRow)]
pub struct MarketRow {
    pub market_id: i32,
    pub symbol: String,
    pub base_ledger_id: i32,
    pub quote_ledger_id: i32,
    pub status: MarketStatus,
    pub price_decimals: i16,
    pub min_base_quantity: Decimal,
    pub min_quote_quantity: Decimal,
    pub quantity_step: Decimal,
    pub price_step: Decimal,
    pub maker_fee_bps: i32,
    pub taker_fee_bps: i32,
}

/// Converts a raw `i128` into a [`Decimal`].
pub fn to_decimal(raw: i128, decimals: i16) -> Result<Decimal, StatusCode> {
    Decimal::try_from_i128_with_scale(raw, decimals as u32)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)
}

/// Scales a raw decimal to the decimal stored in the database.
fn scale_to_decimal(raw: Decimal, decimals: i16) -> Result<Decimal, StatusCode> {
    to_decimal(
        raw.to_i128().ok_or(StatusCode::INTERNAL_SERVER_ERROR)?,
        decimals,
    )
}

#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct Market {
    pub market_id: i32,
    pub symbol: String,
    pub status: MarketStatus,
    pub base_asset: Ledger,
    pub quote_asset: Ledger,
    pub price_decimals: i16,
    #[ts(type = "string")]
    pub min_base_quantity: Decimal,
    #[ts(type = "string")]
    pub min_quote_quantity: Decimal,
    #[ts(type = "string")]
    pub quantity_step: Decimal,
    #[ts(type = "string")]
    pub price_step: Decimal,
    pub maker_fee_bps: i32,
    pub taker_fee_bps: i32,
}

impl Market {
    /// Builds the market from its [`MarketRow`] in the database.
    pub fn from_row(m: MarketRow, base: Ledger, quote: Ledger) -> Result<Self, StatusCode> {
        Ok(Market {
            market_id: m.market_id,
            symbol: m.symbol,
            status: m.status,
            price_decimals: m.price_decimals,
            min_base_quantity: scale_to_decimal(m.min_base_quantity, base.decimals)?,
            quantity_step: scale_to_decimal(m.quantity_step, base.decimals)?,
            min_quote_quantity: scale_to_decimal(m.min_quote_quantity, quote.decimals)?,
            price_step: scale_to_decimal(m.price_step, m.price_decimals)?,
            maker_fee_bps: m.maker_fee_bps,
            taker_fee_bps: m.taker_fee_bps,
            base_asset: base,
            quote_asset: quote,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export)]
pub enum TransferDirection {
    In,  // money came into this account
    Out, // money left this account
}

#[derive(Serialize, TS)]
#[ts(export)]
pub struct Transfer {
    pub transfer_id: Uuid,
    pub direction: TransferDirection,
    pub kind: &'static str,
    #[ts(type = "string")]
    pub amount: Decimal,
    pub timestamp: String,
}

#[derive(Serialize, TS)]
#[ts(export)]
pub struct TransferPage {
    pub items: Vec<Transfer>,
    pub next_cursor: Option<String>, // None means this was the last page
}

#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    FromPrimitive,
    ToPrimitive,
    Serialize,
    Deserialize,
    sqlx::Type,
    TS,
)]
#[repr(i16)]
#[serde(try_from = "i16", into = "i16")]
#[ts(export, as = "i16")]
pub enum AccountCodeType {
    User = 1,
    Fee = 2,
    Source = 3,
    Hold = 4, // this will be created for each order to hold the money the order might spend (not
              // currently implemented)
}

impl AccountCodeType {
    pub fn tb_flags(self) -> tb::AccountFlags {
        match self {
            AccountCodeType::Source => tb::AccountFlags::empty(),
            _ => tb::AccountFlags::DebitsMustNotExceedCredits,
        }
    }
}

impl TryFrom<i16> for AccountCodeType {
    type Error = String;

    fn try_from(value: i16) -> Result<Self, Self::Error> {
        AccountCodeType::from_i16(value).ok_or_else(|| format!("invalid AccountCodeType{}", value))
    }
}

impl From<AccountCodeType> for u16 {
    fn from(value: AccountCodeType) -> Self {
        value.to_u16().expect("enum variants always fit in u16")
    }
}

impl From<AccountCodeType> for i16 {
    fn from(value: AccountCodeType) -> Self {
        value.to_i16().expect("enum variants always fit in i16")
    }
}

#[derive(
    Debug, Clone, Copy, PartialEq, FromPrimitive, ToPrimitive, Serialize, Deserialize, sqlx::Type,
)]
#[repr(i16)]
#[serde(try_from = "i16", into = "i16")]
pub enum TransferCodeType {
    Trade = 1,
    FeeCollection = 2,
    ProvisioningFromSource = 3,
    Hold = 4,
    CloseAccount = 5,
    Refund = 6,
    /// Daily rewards and quests.
    Reward = 7,
}

impl TryFrom<i16> for TransferCodeType {
    type Error = String;

    fn try_from(value: i16) -> Result<Self, Self::Error> {
        TransferCodeType::from_i16(value)
            .ok_or_else(|| format!("invalid TransferCodeType{}", value))
    }
}

impl From<TransferCodeType> for u16 {
    fn from(value: TransferCodeType) -> Self {
        value.to_u16().expect("enum variants always fit in u16")
    }
}

impl From<TransferCodeType> for i16 {
    fn from(value: TransferCodeType) -> Self {
        value.to_i16().expect("enum variants always fit in i16")
    }
}

// enums for serializing the proto enums
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    FromPrimitive,
    ToPrimitive,
    Serialize,
    Deserialize,
    sqlx::Type,
    TS,
)]
#[repr(i16)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum Side {
    Buy = 1,
    Sell = 2,
}

#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    FromPrimitive,
    ToPrimitive,
    Serialize,
    Deserialize,
    sqlx::Type,
    TS,
)]
#[repr(i16)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum OrderType {
    Limit = 1,
    Market = 2,
    StopLimit = 3,
    StopMarket = 4,
}

#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    FromPrimitive,
    ToPrimitive,
    Serialize,
    Deserialize,
    sqlx::Type,
    TS,
)]
#[repr(i16)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum TimeInForce {
    Gtc = 1,
    Gtd = 2,
    Ioc = 3,
    Fok = 4,
}

#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    FromPrimitive,
    ToPrimitive,
    Serialize,
    Deserialize,
    sqlx::Type,
    TS,
)]
#[repr(i16)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum TriggerDirection {
    LastAtOrAbove = 1,
    LastAtOrBelow = 2,
}

// the domain enums share their numbers with the proto ones, these give the proto version for a
// PlaceOrderRequest
impl From<Side> for proto::Side {
    fn from(s: Side) -> Self {
        match s {
            Side::Buy => proto::Side::Buy,
            Side::Sell => proto::Side::Sell,
        }
    }
}

impl From<OrderType> for proto::OrderType {
    fn from(t: OrderType) -> Self {
        match t {
            OrderType::Limit => proto::OrderType::Limit,
            OrderType::Market => proto::OrderType::Market,
            OrderType::StopLimit => proto::OrderType::StopLimit,
            OrderType::StopMarket => proto::OrderType::StopMarket,
        }
    }
}

impl From<TimeInForce> for proto::TimeInForce {
    fn from(t: TimeInForce) -> Self {
        match t {
            TimeInForce::Gtc => proto::TimeInForce::Gtc,
            TimeInForce::Gtd => proto::TimeInForce::Gtd,
            TimeInForce::Ioc => proto::TimeInForce::Ioc,
            TimeInForce::Fok => proto::TimeInForce::Fok,
        }
    }
}

impl From<TriggerDirection> for proto::TriggerDirection {
    fn from(t: TriggerDirection) -> Self {
        match t {
            TriggerDirection::LastAtOrAbove => proto::TriggerDirection::LastAtOrAbove,
            TriggerDirection::LastAtOrBelow => proto::TriggerDirection::LastAtOrBelow,
        }
    }
}

/// The engine's view of the order.
#[derive(Debug, Clone, Copy, PartialEq, FromPrimitive, ToPrimitive, Serialize, sqlx::Type, TS)]
#[repr(i16)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum OrderStatus {
    New = 1,
    PartiallyFilled = 2,
    Filled = 3,
    Cancelled = 4,
    Expired = 5,
    PendingTrigger = 6,
}

#[derive(Debug, Clone, Copy, PartialEq, FromPrimitive, ToPrimitive, Serialize, sqlx::Type, TS)]
#[repr(i16)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum CancelReason {
    UserRequest = 1,
    IocRemainder = 2,
    IocNoFill = 3,
    FokNoFullFill = 4,
    SelfTrade = 5,
    ProtectionPrice = 6,
    Admin = 7,
}

#[derive(Debug, Clone, Copy, PartialEq, FromPrimitive, ToPrimitive, Serialize, sqlx::Type, TS)]
#[repr(i16)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum RejectReason {
    UnknownMarket = 1,
    BadQuantity = 2,
    BadPrice = 3,
    BadOrderParams = 4,
    UnknownOrder = 5,
    OrderNotWorking = 6,
    NotOrderOwner = 7,
    DuplicateCommand = 8,
    Unsupported = 9,
    InternalError = 10,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, sqlx::Type, TS)]
#[sqlx(type_name = "order_submission", rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum Submission {
    Reserving,
    Sent,
    Accepted,
    Rejected,
}

/// How an order comes from SQL.
#[derive(Debug, sqlx::FromRow)]
pub struct OrderRow {
    pub order_id: Uuid,
    pub idempotency_key: Uuid,
    pub user_id: Uuid,
    pub market_id: i32,
    pub base_account_id: Uuid,
    pub quote_account_id: Uuid,
    pub side: Side,
    pub order_type: OrderType,
    pub time_in_force: TimeInForce,
    pub base_quantity: Option<Decimal>,
    pub quote_quantity: Option<Decimal>,
    pub limit_price: Option<Decimal>,
    pub trigger_price: Option<Decimal>,
    pub trigger_direction: Option<TriggerDirection>,
    pub protection_price: Option<Decimal>,
    pub expire_time: Option<String>,
    pub maker_fee_bps: i32,
    pub taker_fee_bps: i32,
    pub reserved_amount: Decimal,
    pub submission: Submission,
    pub reject_reason: Option<RejectReason>,
    pub reject_detail: Option<String>,
    pub status: Option<OrderStatus>,
    pub cancel_reason: Option<CancelReason>,
    pub filled_base_quantity: Decimal,
    pub filled_quote_quantity: Decimal,
    pub created_at: String,
    pub updated_at: String,
}

/// The order as it is actually returned.
#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct Order {
    pub order_id: Uuid,
    pub idempotency_key: Uuid,
    pub user_id: Uuid,
    pub market: String,
    pub base_account_id: Uuid,
    pub quote_account_id: Uuid,

    pub side: Side,
    pub order_type: OrderType,
    pub time_in_force: TimeInForce,

    // exactly one of these two is set
    #[ts(type = "string | null")]
    pub base_quantity: Option<Decimal>,
    #[ts(type = "string | null")]
    pub quote_quantity: Option<Decimal>,

    #[ts(type = "string | null")]
    pub limit_price: Option<Decimal>,
    #[ts(type = "string | null")]
    pub trigger_price: Option<Decimal>,
    pub trigger_direction: Option<TriggerDirection>,
    #[ts(type = "string | null")]
    pub protection_price: Option<Decimal>,
    pub expire_time: Option<String>,

    pub maker_fee_bps: i32,
    pub taker_fee_bps: i32,
    /// In the quote asset for a buy, and in the base asset for a sell.
    #[ts(type = "string")]
    pub reserved_amount: Decimal,
    pub submission: Submission,
    pub reject_reason: Option<RejectReason>,
    pub reject_detail: Option<String>,

    pub status: Option<OrderStatus>,
    pub cancel_reason: Option<CancelReason>,
    #[ts(type = "string")]
    pub filled_base_quantity: Decimal,
    #[ts(type = "string")]
    pub filled_quote_quantity: Decimal,

    pub created_at: String,
    pub updated_at: String,
}

/// Same as [`scale_to_decimal`], for the columns that can be null.
fn scale_option(raw: Option<Decimal>, decimals: i16) -> Result<Option<Decimal>, StatusCode> {
    raw.map(|r| scale_to_decimal(r, decimals)).transpose()
}

impl Order {
    /// Builds the order from its [`OrderRow`] in the database.
    pub fn from_row(
        o: OrderRow,
        market: &MarketRow,
        base: &Ledger,
        quote: &Ledger,
    ) -> Result<Self, StatusCode> {
        let reserved_decimals = match o.side {
            Side::Buy => quote.decimals,
            Side::Sell => base.decimals,
        };
        Ok(Order {
            order_id: o.order_id,
            idempotency_key: o.idempotency_key,
            user_id: o.user_id,
            market: market.symbol.clone(),
            base_account_id: o.base_account_id,
            quote_account_id: o.quote_account_id,
            side: o.side,
            order_type: o.order_type,
            time_in_force: o.time_in_force,
            base_quantity: scale_option(o.base_quantity, base.decimals)?,
            quote_quantity: scale_option(o.quote_quantity, quote.decimals)?,
            limit_price: scale_option(o.limit_price, market.price_decimals)?,
            trigger_price: scale_option(o.trigger_price, market.price_decimals)?,
            trigger_direction: o.trigger_direction,
            protection_price: scale_option(o.protection_price, market.price_decimals)?,
            expire_time: o.expire_time,
            maker_fee_bps: o.maker_fee_bps,
            taker_fee_bps: o.taker_fee_bps,
            reserved_amount: scale_to_decimal(o.reserved_amount, reserved_decimals)?,
            submission: o.submission,
            reject_reason: o.reject_reason,
            reject_detail: o.reject_detail,
            status: o.status,
            cancel_reason: o.cancel_reason,
            filled_base_quantity: scale_to_decimal(o.filled_base_quantity, base.decimals)?,
            filled_quote_quantity: scale_to_decimal(o.filled_quote_quantity, quote.decimals)?,
            created_at: o.created_at,
            updated_at: o.updated_at,
        })
    }
}

#[derive(Serialize, TS)]
#[ts(export)]
pub struct OrderPage {
    pub items: Vec<Order>,
    pub next_cursor: Option<String>, // None means this was the last page
}

/// How a trade comes from SQL.
#[derive(Debug, sqlx::FromRow)]
pub struct TradeRow {
    pub trade_id: Uuid,
    pub market_id: i32,
    pub buyer_order_id: Uuid,
    pub seller_order_id: Uuid,
    pub price: Decimal,
    pub base_quantity: Decimal,
    pub quote_quantity: Decimal,
    pub buyer_fee: Decimal,
    pub seller_fee: Decimal,
    pub taker_side: Side,
    pub engine_time: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct Trade {
    pub trade_id: Uuid,
    pub market: String,
    pub buyer_order_id: Uuid,
    pub seller_order_id: Uuid,
    #[ts(type = "string")]
    pub price: Decimal,
    #[ts(type = "string")]
    pub base_quantity: Decimal,
    #[ts(type = "string")]
    pub quote_quantity: Decimal,
    #[ts(type = "string")]
    pub buyer_fee: Decimal,
    #[ts(type = "string")]
    pub seller_fee: Decimal,
    pub taker_side: Side,
    pub engine_time: String,
    pub created_at: String,
}

impl Trade {
    /// Builds the trade from its [`TradeRow`] in the database.
    pub fn from_row(
        t: TradeRow,
        market: &MarketRow,
        base: &Ledger,
        quote: &Ledger,
    ) -> Result<Self, StatusCode> {
        Ok(Trade {
            trade_id: t.trade_id,
            market: market.symbol.clone(),
            buyer_order_id: t.buyer_order_id,
            seller_order_id: t.seller_order_id,
            price: scale_to_decimal(t.price, market.price_decimals)?,
            base_quantity: scale_to_decimal(t.base_quantity, base.decimals)?,
            quote_quantity: scale_to_decimal(t.quote_quantity, quote.decimals)?,
            buyer_fee: scale_to_decimal(t.buyer_fee, quote.decimals)?,
            seller_fee: scale_to_decimal(t.seller_fee, quote.decimals)?,
            taker_side: t.taker_side,
            engine_time: t.engine_time,
            created_at: t.created_at,
        })
    }
}

#[derive(Serialize, TS)]
#[ts(export)]
pub struct TradePage {
    pub items: Vec<Trade>,
    pub next_cursor: Option<String>, // None means this was the last page
}

#[derive(Debug, sqlx::FromRow)]
pub struct UserTradeRow {
    pub trade_id: Uuid,
    pub market_id: i32,
    pub order_id: Uuid,
    pub side: Side,
    pub price: Decimal,
    pub base_quantity: Decimal,
    pub quote_quantity: Decimal,
    pub fee: Decimal,
    pub is_taker: bool,
    pub engine_time: String,
}

#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct UserTrade {
    pub trade_id: Uuid,
    pub market: String,
    pub order_id: Uuid,
    pub side: Side,
    #[ts(type = "string")]
    pub price: Decimal,
    #[ts(type = "string")]
    pub base_quantity: Decimal,
    #[ts(type = "string")]
    pub quote_quantity: Decimal,
    /// What this side paid, in the quote currency.
    #[ts(type = "string")]
    pub fee: Decimal,
    pub is_taker: bool,
    pub engine_time: String,
}

impl UserTrade {
    pub fn from_row(
        t: UserTradeRow,
        market: &MarketRow,
        base: &Ledger,
        quote: &Ledger,
    ) -> Result<Self, StatusCode> {
        Ok(UserTrade {
            trade_id: t.trade_id,
            market: market.symbol.clone(),
            order_id: t.order_id,
            side: t.side,
            price: scale_to_decimal(t.price, market.price_decimals)?,
            base_quantity: scale_to_decimal(t.base_quantity, base.decimals)?,
            quote_quantity: scale_to_decimal(t.quote_quantity, quote.decimals)?,
            fee: scale_to_decimal(t.fee, quote.decimals)?,
            is_taker: t.is_taker,
            engine_time: t.engine_time,
        })
    }
}

#[derive(Serialize, TS)]
#[ts(export)]
pub struct UserTradePage {
    pub items: Vec<UserTrade>,
    pub next_cursor: Option<String>, // None means this was the last page
}

/// How one price level of the book comes from SQL.
#[derive(Debug, sqlx::FromRow)]
pub struct BookLevelRow {
    pub side: Side,
    pub price: Decimal,
    pub quantity: Decimal,
}

#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct BookLevel {
    #[ts(type = "string")]
    pub price: Decimal,
    #[ts(type = "string")]
    pub quantity: Decimal,
}

#[derive(Serialize, TS)]
#[ts(export)]
pub struct OrderBook {
    pub market: String,
    pub bids: Vec<BookLevel>, // highest price first
    pub asks: Vec<BookLevel>, // lowest price first
}

impl OrderBook {
    /// Builds the book from its levels, which come best price first within each side.
    pub fn from_rows(
        rows: Vec<BookLevelRow>,
        market: &MarketRow,
        base: &Ledger,
    ) -> Result<Self, StatusCode> {
        let mut book = OrderBook {
            market: market.symbol.clone(),
            bids: Vec::new(),
            asks: Vec::new(),
        };
        for row in rows {
            let level = BookLevel {
                price: scale_to_decimal(row.price, market.price_decimals)?,
                quantity: scale_to_decimal(row.quantity, base.decimals)?,
            };
            match row.side {
                Side::Buy => book.bids.push(level),
                Side::Sell => book.asks.push(level),
            }
        }
        Ok(book)
    }
}

#[derive(Debug, sqlx::FromRow)]
pub struct TickerStats {
    pub last_price: Option<Decimal>,
    /// the latest trade from before the window
    pub previous_price: Option<Decimal>,
    pub open: Option<Decimal>,
    pub high: Option<Decimal>,
    pub low: Option<Decimal>,
    pub base_volume: Decimal,
    pub quote_volume: Decimal,
    pub trade_count: i64,
}

#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct Ticker {
    pub market: String,
    /// Price of the latest trade ever. Null only if the market never traded.
    #[ts(type = "string | null")]
    pub last_price: Option<Decimal>,
    // the next five are null when there were no trades in the window
    #[ts(type = "string | null")]
    pub open: Option<Decimal>,
    #[ts(type = "string | null")]
    pub high: Option<Decimal>,
    #[ts(type = "string | null")]
    pub low: Option<Decimal>,
    /// `last_price` minus the last price from before the window, or minus `open` if the market
    /// hadn't traded before it
    #[ts(type = "string | null")]
    pub change: Option<Decimal>,

    /// `change` as a percentage of the price it is measured from
    #[ts(type = "string | null")]
    pub change_percent: Option<Decimal>,

    #[ts(type = "string")]
    pub base_volume: Decimal,
    #[ts(type = "string")]
    pub quote_volume: Decimal,
    #[ts(type = "number")]
    pub trade_count: i64,
}

impl Ticker {
    pub fn from_row(
        t: TickerStats,
        market: &MarketRow,
        base: &Ledger,
        quote: &Ledger,
    ) -> Result<Self, StatusCode> {
        let last_price = scale_option(t.last_price, market.price_decimals)?;
        let open = scale_option(t.open, market.price_decimals)?;

        // no trades in the window, no change to show
        let from = match scale_option(t.previous_price, market.price_decimals)? {
            Some(previous) if open.is_some() => Some(previous),
            _ => open,
        };

        let (change, change_percent) = match (last_price, from) {
            (Some(last), Some(from)) => {
                let change = last - from;
                let percent = change
                    .checked_div(from)
                    .and_then(|r| r.checked_mul(Decimal::ONE_HUNDRED))
                    .ok_or(StatusCode::INTERNAL_SERVER_ERROR)?;
                (Some(change), Some(percent))
            }
            _ => (None, None),
        };

        Ok(Ticker {
            market: market.symbol.clone(),
            last_price,
            open,
            high: scale_option(t.high, market.price_decimals)?,
            low: scale_option(t.low, market.price_decimals)?,
            change,
            change_percent,
            base_volume: scale_to_decimal(t.base_volume, base.decimals)?,
            quote_volume: scale_to_decimal(t.quote_volume, quote.decimals)?,
            trade_count: t.trade_count,
        })
    }
}

#[cfg(test)]
mod transfer_code_tests {
    use super::*;

    #[test]
    fn refund_code_roundtrips_as_six() {
        assert_eq!(u16::from(TransferCodeType::Refund), 6);
        assert!(matches!(
            TransferCodeType::try_from(6i16),
            Ok(TransferCodeType::Refund)
        ));
    }
}

#[cfg(test)]
mod order_domain_tests {
    use super::*;

    #[test]
    fn reject_reason_internal_error_is_ten() {
        assert_eq!(
            RejectReason::from_i32(10),
            Some(RejectReason::InternalError)
        );
    }

    #[test]
    fn domain_enums_map_to_proto_numbers() {
        for (domain, proto) in [
            (Side::Buy as i32, proto::Side::from(Side::Buy) as i32),
            (Side::Sell as i32, proto::Side::from(Side::Sell) as i32),
        ] {
            assert_eq!(domain, proto);
        }
        for t in [
            OrderType::Limit,
            OrderType::Market,
            OrderType::StopLimit,
            OrderType::StopMarket,
        ] {
            assert_eq!(t as i32, proto::OrderType::from(t) as i32);
        }
        for t in [
            TimeInForce::Gtc,
            TimeInForce::Gtd,
            TimeInForce::Ioc,
            TimeInForce::Fok,
        ] {
            assert_eq!(t as i32, proto::TimeInForce::from(t) as i32);
        }
        for t in [
            TriggerDirection::LastAtOrAbove,
            TriggerDirection::LastAtOrBelow,
        ] {
            assert_eq!(t as i32, proto::TriggerDirection::from(t) as i32);
        }
    }
}

#[cfg(test)]
mod ticker_tests {
    use super::*;

    /// The change of a market with 2 price decimals, from raw prices.
    fn change(last: i64, open: Option<i64>, previous: Option<i64>) -> Option<String> {
        let market = MarketRow {
            market_id: 1,
            symbol: "GOOGL-EUR".to_string(),
            base_ledger_id: 1,
            quote_ledger_id: 2,
            status: MarketStatus::Trading,
            price_decimals: 2,
            min_base_quantity: Decimal::ONE,
            min_quote_quantity: Decimal::ONE,
            quantity_step: Decimal::ONE,
            price_step: Decimal::ONE,
            maker_fee_bps: 0,
            taker_fee_bps: 0,
        };
        let ledger = Ledger {
            ledger_id: 1,
            symbol: "EUR".to_string(),
            name: "Euro".to_string(),
            decimals: 2,
            enabled: true,
        };
        let stats = TickerStats {
            last_price: Some(Decimal::from(last)),
            previous_price: previous.map(Decimal::from),
            open: open.map(Decimal::from),
            high: open.map(Decimal::from),
            low: open.map(Decimal::from),
            base_volume: Decimal::ZERO,
            quote_volume: Decimal::ZERO,
            trade_count: i64::from(open.is_some()),
        };
        let ticker = Ticker::from_row(stats, &market, &ledger, &ledger).unwrap();
        ticker.change.map(|c| c.to_string())
    }

    #[test]
    fn change_is_against_the_last_price_before_the_window() {
        assert_eq!(
            change(200, Some(200), Some(26783)),
            Some("-265.83".to_string())
        );
    }

    #[test]
    fn change_is_against_the_first_trade_when_there_was_none_before() {
        assert_eq!(change(300, Some(200), None), Some("1.00".to_string()));
    }

    #[test]
    fn no_trades_in_the_window_means_no_change() {
        assert_eq!(change(200, None, Some(200)), None);
    }
}
