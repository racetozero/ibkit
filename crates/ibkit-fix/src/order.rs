//! Typed IB order features for the [`crate::Client`] API.
//!
//! Each typed value lowers into the TWS [`Order`] fields that the
//! [`crate::ib`] builders already map to IB's FIX tags, so there is one
//! mapping from orders to tags. [`IbOrder`] adds IB's order types (pegs,
//! trailing stops, volatility, ...) as constructors next to TWS's
//! `Order::limit`, and the IB features (algos, OCA, adjustable stops,
//! conditions, CME, MiFIR, short sales, ...) as builder methods. IB tags
//! that have no TWS `Order` field are the typed fields of [`Extras`].

use crate::ib::{self, MappingError};
use crate::message::Message;
use crate::tags;
pub use ibkit_tws::types::CompeteOffset;
use ibkit_tws::types::{Contract, Order, OrderCondition, TagValue};
use serde::{Deserialize, Serialize};

/// Buy or sell; the same variants as `ibkit::Side` of the TWS API. A short
/// sale is a sell marked with [`IbOrder::short_sale`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Side {
    Buy,
    Sell,
}

impl From<Side> for String {
    fn from(side: Side) -> String {
        match side {
            Side::Buy => "BUY",
            Side::Sell => "SELL",
        }
        .into()
    }
}

/// A trailing amount: an absolute price offset or a percentage.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Trail {
    Amount(f64),
    Percent(f64),
}

/// Peg-to-best (40=E2M) options; `None` leaves IB's default.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PegBest {
    /// Smallest size of the better orders to compete with (8411, IB default 100).
    pub min_compete_size: Option<i32>,
    /// How far the price may move to compete (8412).
    pub compete_against_best_offset: Option<CompeteOffset>,
    /// Offsets from the midpoint at even and odd ticks (8403, 8404).
    pub even_mid_offset: Option<f64>,
    pub odd_mid_offset: Option<f64>,
}

/// Option order pegged to the stock price by a delta (40=P 18=s, BOX only).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PegToStock {
    /// The first limit price (99).
    pub starting_price: f64,
    /// The stock price the midpoint is compared with (6151).
    pub reference_price: f64,
    /// Percent, -100 to 100 (6154).
    pub delta: f64,
    /// The order is cancelled when the stock leaves this range (6152, 6153).
    pub range: Option<(f64, f64)>,
}

/// Pegged-to-benchmark order (40=PB).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PegToBenchmark {
    pub starting_price: f64,
    /// Price of the reference contract (6580).
    pub reference_price: f64,
    pub range: Option<(f64, f64)>,
    /// The peg moves `amount` per `per_reference_change` of the reference
    /// (6938, 6939); `decrease` moves it the other way.
    pub change: Option<PegChange>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PegChange {
    pub amount: f64,
    pub per_reference_change: f64,
    #[serde(default)]
    pub decrease: bool,
}

/// Server-managed volatility order (40=2 with 9816).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Volatility {
    /// Implied volatility in percent (9816).
    pub percent: f64,
    pub period: VolatilityPeriod,
    /// Update the limit price as the volatility calculation changes (6275=2).
    #[serde(default)]
    pub continuous_update: bool,
    pub reference: VolatilityReference,
    /// Hedge order IB sends when the option fills (6290).
    #[serde(default)]
    pub hedge: Hedge,
    /// The order is cancelled when the underlying leaves this range (6152, 6153).
    pub underlying_range: Option<(f64, f64)>,
}

/// VolatType (6280).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum VolatilityPeriod {
    Daily,
    Annual,
}

/// UnderlyingRefPrice (6279).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum VolatilityReference {
    Midpoint,
    BidOrAsk,
}

/// HedgingType (6290).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Hedge {
    #[default]
    None,
    Market,
    Limit,
    Relative,
}

/// Start and end of an algo (8708, 8702), as TWS times (`yyyymmdd-hh:mm:ss`
/// UTC or `hh:mm:ss US/Eastern`), and whether it may run past the end (8700).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AlgoWindow {
    pub start: Option<String>,
    pub end: Option<String>,
    pub allow_past_end: bool,
}

/// RiskAversion (8707).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RiskAversion {
    Aggressive,
    Passive,
    Neutral,
    GetDone,
}

/// AdaptivePriority (8719).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AdaptivePriority {
    Urgent,
    Normal,
    Patient,
}

/// An IB algo (18=e, 847=strategy). IB runs algos in regular trading hours
/// only; percentages are fractions (0.1 is 10 %).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    tag = "type"
)]
pub enum Algo {
    /// Stocks and futures.
    Vwap {
        max_pct_vol: Option<f64>,
        #[serde(default)]
        window: AlgoWindow,
        #[serde(default)]
        no_take_liq: bool,
        /// EU exchanges only (8720).
        #[serde(default)]
        opt_out_closing_auction: bool,
    },
    /// Stocks and futures.
    PctVol {
        pct_vol: f64,
        #[serde(default)]
        window: AlgoWindow,
        #[serde(default)]
        no_take_liq: bool,
        /// Futures only (8762).
        #[serde(default)]
        include_block_trades: bool,
    },
    ArrivalPx {
        max_pct_vol: f64,
        risk_aversion: RiskAversion,
        #[serde(default)]
        window: AlgoWindow,
        #[serde(default)]
        force_completion: bool,
    },
    /// Stocks, options and futures.
    Twap {
        #[serde(default)]
        window: AlgoWindow,
    },
    /// Stocks and futures.
    DarkIce {
        display_size: i32,
        #[serde(default)]
        window: AlgoWindow,
    },
    /// Accumulate/distribute: stocks, options and futures.
    AccumulateDistribute {
        component_size: i32,
        /// Seconds (8713).
        time_between_orders: Option<i32>,
        #[serde(default)]
        randomize_time: bool,
        #[serde(default)]
        randomize_size: bool,
        #[serde(default)]
        catch_up: bool,
        #[serde(default)]
        wait_for_fill: bool,
        #[serde(default)]
        window: AlgoWindow,
    },
    /// Stocks, options and futures.
    Adaptive { priority: AdaptivePriority },
    ClosePx {
        max_pct_vol: f64,
        risk_aversion: RiskAversion,
        start: Option<String>,
        #[serde(default)]
        force_completion: bool,
    },
    /// Options.
    MinImpact { max_pct_vol: f64 },
    /// Options.
    BalanceImpactRisk {
        max_pct_vol: f64,
        risk_aversion: RiskAversion,
        #[serde(default)]
        force_completion: bool,
    },
}

/// OCAHandlingMethod (6209) of an OCA group (583=`IBOCAGROUP <name>`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum OcaType {
    CancelWithBlock,
    ReduceWithBlock,
    ReduceNonBlock,
}

/// Adjustable stop (barrier, 6257 to 6269): when the price reaches
/// `trigger`, the stop order becomes `adjusted`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdjustableStop {
    pub trigger: f64,
    pub adjusted: Adjusted,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    tag = "type"
)]
pub enum Adjusted {
    Stop { stop: f64 },
    StopLimit { stop: f64, limit: f64 },
    Trail { stop: f64, trail: Trail },
    TrailLimit { stop: f64, limit: f64, trail: Trail },
}

/// What a met condition does (6579).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ConditionAction {
    Submit,
    Cancel,
}

/// BOX price improvement auction strategy (6173).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AuctionStrategy {
    Match,
    Improve,
    Transparent,
}

/// Stop trigger method (6115).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TriggerMethod {
    DoubleBidAsk,
    Last,
    DoubleLast,
    BidAsk,
    LastOrBidAsk,
}

/// MiFIR transaction reporting: who decided and who executed (8237, 8243,
/// 8254, 8255), by the short code IB assigned to the person or algo.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Mifir {
    pub decision: Option<Decider>,
    pub execution: Option<Decider>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Decider {
    Person(String),
    Algo(String),
}

/// How the shares of a US stock short sale are located.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    tag = "type"
)]
pub enum ShortSale {
    /// IB locates and borrows the shares (accounts that clear with IB).
    IbLocates,
    /// The clearing broker on file with IB lends the shares (6086=1).
    ClearingBroker,
    /// Another broker lends the shares (6086=2, 114=N, 5700=MPID).
    OtherBroker { mpid: String },
    /// Short exempt under SEC rule 201 (54=6, 1688), for execution-only
    /// broker-dealers.
    Exempt { reason: ExemptReason },
}

/// ShortSaleExemptionReason (1688, 1689). IB rejects `AboveNbb`, accepts
/// `OddLot` only below one round lot, and `RisklessPrincipal` and `Vwap`
/// only on done-away orders.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ExemptReason {
    Unknown = 0,
    IncomingShortSaleExempt = 1,
    AboveNbb = 2,
    DelayedDelivery = 3,
    OddLot = 4,
    DomesticArbitrage = 5,
    InternationalArbitrage = 6,
    UnderwriterOrSyndicate = 7,
    RisklessPrincipal = 8,
    Vwap = 9,
}

/// IB's FIX order types and features on the TWS [`Order`]. Bring the trait
/// into scope (`use ibkit_fix::IbOrder`) and write `Order::midpoint_peg(..)`
/// next to TWS's `Order::limit(..)`.
pub trait IbOrder: Sized {
    fn market_on_close(side: Side, quantity: f64) -> Self;
    fn limit_on_close(side: Side, quantity: f64, limit: f64) -> Self;
    fn market_if_touched(side: Side, quantity: f64, trigger: f64) -> Self;
    fn limit_if_touched(side: Side, quantity: f64, trigger: f64, limit: f64) -> Self;
    /// Primary peg: bid plus `offset` for a buy, ask minus `offset` for a sell.
    fn relative(side: Side, quantity: f64, offset: f64, limit: f64) -> Self;
    /// Pegged to the other side of the market (offer for a buy) by `offset`.
    fn market_peg(side: Side, quantity: f64, offset: f64) -> Self;
    fn midpoint_peg(side: Side, quantity: f64, limit: f64) -> Self;
    fn passive_relative(side: Side, quantity: f64, offset: f64, limit: f64) -> Self;
    fn peg_to_best(side: Side, quantity: f64, limit: f64, options: PegBest) -> Self;
    fn peg_to_stock(side: Side, quantity: f64, peg: PegToStock) -> Self;
    fn peg_to_benchmark(side: Side, quantity: f64, peg: PegToBenchmark) -> Self;
    fn trailing_stop(side: Side, quantity: f64, trail: Trail) -> Self;
    /// The limit is `limit_offset` from the stop price when the stop triggers.
    fn trailing_stop_limit(
        side: Side,
        quantity: f64,
        limit: f64,
        trail: Trail,
        limit_offset: f64,
    ) -> Self;
    fn snap_to_market(side: Side, quantity: f64, offset: f64) -> Self;
    fn snap_to_midpoint(side: Side, quantity: f64, offset: f64) -> Self;
    fn midprice(side: Side, quantity: f64, price_cap: Option<f64>) -> Self;
    fn volatility(side: Side, quantity: f64, volatility: Volatility) -> Self;

    fn algo(self, algo: Algo) -> Self;
    fn oca(self, group: &str, kind: OcaType) -> Self;
    fn adjustable_stop(self, stop: AdjustableStop) -> Self;
    /// Submit or cancel the order when the conditions are met; conditions
    /// identify their contract by conId (6123).
    fn conditions(
        self,
        conditions: Vec<OrderCondition>,
        then: ConditionAction,
        outside_rth: bool,
    ) -> Self;
    /// CME tags required on futures: manual (1028=Y) or automated entry,
    /// and the operator (8089). SenderLocationID (142) is
    /// `Connect::sender_location_id` or [`Extras::sender_location_id`].
    fn cme(self, manual: bool, operator: &str) -> Self;
    fn mifir(self, mifir: Mifir) -> Self;
    fn short_sale(self, short_sale: ShortSale) -> Self;
    fn auction(self, strategy: AuctionStrategy) -> Self;
    /// Child of a pair trade (6665=3, 6666); set [`Extras::parent`] to the
    /// first order's ClOrdID.
    fn pair_trade(self, ratio: f64) -> Self;
    fn trigger(self, method: TriggerMethod) -> Self;
    /// Rest `seconds` in the IBKR ATS before SMART routing (8405); IB needs
    /// not held (6287=1) for it, which this sets.
    fn ats_reroute(self, seconds: i32) -> Self;
    /// SMART combo legs may fill apart (6248=1); IB requires it on
    /// stock-stock combos.
    fn non_guaranteed(self) -> Self;
}

fn base(side: Side, quantity: f64, order_type: &str) -> Order {
    Order {
        action: side.into(),
        total_quantity: quantity,
        order_type: order_type.into(),
        ..Order::default()
    }
}

fn param(params: &mut Vec<TagValue>, tag: &str, value: impl ToString) {
    params.push(TagValue {
        tag: tag.into(),
        value: value.to_string(),
    });
}

fn flag(params: &mut Vec<TagValue>, tag: &str, on: bool) {
    if on {
        param(params, tag, 1);
    }
}

fn window(params: &mut Vec<TagValue>, w: &AlgoWindow) {
    if let Some(s) = &w.start {
        param(params, "startTime", s);
    }
    if let Some(e) = &w.end {
        param(params, "endTime", e);
    }
    flag(params, "allowPastEndTime", w.allow_past_end);
}

fn risk(r: RiskAversion) -> &'static str {
    match r {
        RiskAversion::Aggressive => "Aggr",
        RiskAversion::Passive => "Pass",
        RiskAversion::Neutral => "Neut",
        RiskAversion::GetDone => "GetDon",
    }
}

impl IbOrder for Order {
    fn market_on_close(side: Side, quantity: f64) -> Self {
        base(side, quantity, "MOC")
    }

    fn limit_on_close(side: Side, quantity: f64, limit: f64) -> Self {
        Order {
            lmt_price: limit,
            ..base(side, quantity, "LOC")
        }
    }

    fn market_if_touched(side: Side, quantity: f64, trigger: f64) -> Self {
        Order {
            aux_price: trigger,
            ..base(side, quantity, "MIT")
        }
    }

    fn limit_if_touched(side: Side, quantity: f64, trigger: f64, limit: f64) -> Self {
        Order {
            aux_price: trigger,
            lmt_price: limit,
            ..base(side, quantity, "LIT")
        }
    }

    fn relative(side: Side, quantity: f64, offset: f64, limit: f64) -> Self {
        Order {
            aux_price: offset,
            lmt_price: limit,
            ..base(side, quantity, "REL")
        }
    }

    fn market_peg(side: Side, quantity: f64, offset: f64) -> Self {
        Order {
            aux_price: offset,
            ..base(side, quantity, "PEG MKT")
        }
    }

    fn midpoint_peg(side: Side, quantity: f64, limit: f64) -> Self {
        Order {
            lmt_price: limit,
            ..base(side, quantity, "PEG MID")
        }
    }

    fn passive_relative(side: Side, quantity: f64, offset: f64, limit: f64) -> Self {
        Order {
            aux_price: offset,
            lmt_price: limit,
            ..base(side, quantity, "PASSV REL")
        }
    }

    fn peg_to_best(side: Side, quantity: f64, limit: f64, options: PegBest) -> Self {
        let mut o = Order {
            lmt_price: limit,
            ..base(side, quantity, "PEG BEST")
        };
        if let Some(size) = options.min_compete_size {
            o.min_compete_size = size;
        }
        o.compete_against_best_offset = options.compete_against_best_offset;
        if let Some(v) = options.even_mid_offset {
            o.mid_offset_at_whole = v;
        }
        if let Some(v) = options.odd_mid_offset {
            o.mid_offset_at_half = v;
        }
        o
    }

    fn peg_to_stock(side: Side, quantity: f64, peg: PegToStock) -> Self {
        let mut o = Order {
            starting_price: peg.starting_price,
            stock_ref_price: peg.reference_price,
            delta: peg.delta,
            ..base(side, quantity, "PEG STK")
        };
        if let Some((lower, upper)) = peg.range {
            o.stock_range_lower = lower;
            o.stock_range_upper = upper;
        }
        o
    }

    fn peg_to_benchmark(side: Side, quantity: f64, peg: PegToBenchmark) -> Self {
        let mut o = Order {
            lmt_price: peg.starting_price,
            stock_ref_price: peg.reference_price,
            ..base(side, quantity, "PEG BENCH")
        };
        if let Some((lower, upper)) = peg.range {
            o.stock_range_lower = lower;
            o.stock_range_upper = upper;
        }
        if let Some(c) = peg.change {
            o.pegged_change_amount = c.amount;
            o.reference_change_amount = c.per_reference_change;
            o.is_pegged_change_amount_decrease = c.decrease;
        }
        o
    }

    fn trailing_stop(side: Side, quantity: f64, trail: Trail) -> Self {
        let mut o = base(side, quantity, "TRAIL");
        match trail {
            Trail::Amount(a) => o.aux_price = a,
            Trail::Percent(p) => o.trailing_percent = p,
        }
        o
    }

    fn trailing_stop_limit(
        side: Side,
        quantity: f64,
        limit: f64,
        trail: Trail,
        limit_offset: f64,
    ) -> Self {
        let mut o = Order {
            lmt_price: limit,
            lmt_price_offset: limit_offset,
            ..base(side, quantity, "TRAIL LIMIT")
        };
        match trail {
            Trail::Amount(a) => o.aux_price = a,
            Trail::Percent(p) => o.trailing_percent = p,
        }
        o
    }

    fn snap_to_market(side: Side, quantity: f64, offset: f64) -> Self {
        Order {
            aux_price: offset,
            ..base(side, quantity, "SNAP MKT")
        }
    }

    fn snap_to_midpoint(side: Side, quantity: f64, offset: f64) -> Self {
        Order {
            aux_price: offset,
            ..base(side, quantity, "SNAP MID")
        }
    }

    fn midprice(side: Side, quantity: f64, price_cap: Option<f64>) -> Self {
        let mut o = base(side, quantity, "MIDPRICE");
        if let Some(cap) = price_cap {
            o.lmt_price = cap;
        }
        o
    }

    fn volatility(side: Side, quantity: f64, v: Volatility) -> Self {
        let mut o = Order {
            volatility: v.percent,
            volatility_type: match v.period {
                VolatilityPeriod::Daily => 1,
                VolatilityPeriod::Annual => 2,
            },
            continuous_update: v.continuous_update,
            reference_price_type: match v.reference {
                VolatilityReference::Midpoint => 1,
                VolatilityReference::BidOrAsk => 2,
            },
            delta_neutral_order_type: match v.hedge {
                Hedge::None => "",
                Hedge::Market => "MKT",
                Hedge::Limit => "LMT",
                Hedge::Relative => "REL",
            }
            .into(),
            ..base(side, quantity, "VOL")
        };
        if let Some((lower, upper)) = v.underlying_range {
            o.stock_range_lower = lower;
            o.stock_range_upper = upper;
        }
        o
    }

    fn algo(mut self, algo: Algo) -> Self {
        let mut p = Vec::new();
        let strategy = match &algo {
            Algo::Vwap {
                max_pct_vol,
                window: w,
                no_take_liq,
                opt_out_closing_auction,
            } => {
                if let Some(v) = max_pct_vol {
                    param(&mut p, "maxPctVol", v);
                }
                window(&mut p, w);
                flag(&mut p, "noTakeLiq", *no_take_liq);
                flag(&mut p, "optOutClosingAuction", *opt_out_closing_auction);
                "Vwap"
            }
            Algo::PctVol {
                pct_vol,
                window: w,
                no_take_liq,
                include_block_trades,
            } => {
                param(&mut p, "pctVol", pct_vol);
                window(&mut p, w);
                flag(&mut p, "noTakeLiq", *no_take_liq);
                flag(&mut p, "includeBlockTrades", *include_block_trades);
                "PctVol"
            }
            Algo::ArrivalPx {
                max_pct_vol,
                risk_aversion,
                window: w,
                force_completion,
            } => {
                param(&mut p, "maxPctVol", max_pct_vol);
                param(&mut p, "riskAversion", risk(*risk_aversion));
                window(&mut p, w);
                flag(&mut p, "forceCompletion", *force_completion);
                "ArrivalPx"
            }
            Algo::Twap { window: w } => {
                window(&mut p, w);
                "Twap"
            }
            Algo::DarkIce {
                display_size,
                window: w,
            } => {
                param(&mut p, "displaySize", display_size);
                window(&mut p, w);
                "DarkIce"
            }
            Algo::AccumulateDistribute {
                component_size,
                time_between_orders,
                randomize_time,
                randomize_size,
                catch_up,
                wait_for_fill,
                window: w,
            } => {
                param(&mut p, "componentSize", component_size);
                if let Some(t) = time_between_orders {
                    param(&mut p, "timeBetweenOrders", t);
                }
                flag(&mut p, "randomizeTime20", *randomize_time);
                flag(&mut p, "randomizeSize55", *randomize_size);
                flag(&mut p, "catchUp", *catch_up);
                flag(&mut p, "waitForFill", *wait_for_fill);
                window(&mut p, w);
                "AD"
            }
            Algo::Adaptive { priority } => {
                let v = match priority {
                    AdaptivePriority::Urgent => "Urgent",
                    AdaptivePriority::Normal => "Normal",
                    AdaptivePriority::Patient => "Patient",
                };
                param(&mut p, "adaptivePriority", v);
                "Adaptive"
            }
            Algo::ClosePx {
                max_pct_vol,
                risk_aversion,
                start,
                force_completion,
            } => {
                param(&mut p, "maxPctVol", max_pct_vol);
                param(&mut p, "riskAversion", risk(*risk_aversion));
                if let Some(s) = start {
                    param(&mut p, "startTime", s);
                }
                flag(&mut p, "forceCompletion", *force_completion);
                "ClosePx"
            }
            Algo::MinImpact { max_pct_vol } => {
                param(&mut p, "maxPctVol", max_pct_vol);
                "MinImpact"
            }
            Algo::BalanceImpactRisk {
                max_pct_vol,
                risk_aversion,
                force_completion,
            } => {
                param(&mut p, "maxPctVol", max_pct_vol);
                param(&mut p, "riskAversion", risk(*risk_aversion));
                flag(&mut p, "forceCompletion", *force_completion);
                "BalanceImpactRisk"
            }
        };
        self.algo_strategy = strategy.into();
        self.algo_params = p;
        self
    }

    fn oca(mut self, group: &str, kind: OcaType) -> Self {
        self.oca_group = group.into();
        self.oca_type = match kind {
            OcaType::CancelWithBlock => 1,
            OcaType::ReduceWithBlock => 2,
            OcaType::ReduceNonBlock => 3,
        };
        self
    }

    fn adjustable_stop(mut self, stop: AdjustableStop) -> Self {
        self.trigger_price = stop.trigger;
        let (kind, stop_price, limit, trail) = match stop.adjusted {
            Adjusted::Stop { stop } => ("STP", stop, None, None),
            Adjusted::StopLimit { stop, limit } => ("STP LMT", stop, Some(limit), None),
            Adjusted::Trail { stop, trail } => ("TRAIL", stop, None, Some(trail)),
            Adjusted::TrailLimit { stop, limit, trail } => {
                ("TRAIL LIMIT", stop, Some(limit), Some(trail))
            }
        };
        self.adjusted_order_type = kind.into();
        self.adjusted_stop_price = stop_price;
        if let Some(l) = limit {
            self.adjusted_stop_limit_price = l;
        }
        match trail {
            Some(Trail::Amount(a)) => {
                self.adjusted_trailing_amount = a;
                self.adjustable_trailing_unit = 0;
            }
            Some(Trail::Percent(p)) => {
                self.adjusted_trailing_amount = p;
                self.adjustable_trailing_unit = 1;
            }
            None => {}
        }
        self
    }

    fn conditions(
        mut self,
        conditions: Vec<OrderCondition>,
        then: ConditionAction,
        outside_rth: bool,
    ) -> Self {
        self.conditions = conditions;
        self.conditions_cancel_order = then == ConditionAction::Cancel;
        self.conditions_ignore_rth = outside_rth;
        self
    }

    fn cme(mut self, manual: bool, operator: &str) -> Self {
        self.manual_order_indicator = i32::from(manual);
        self.ext_operator = operator.into();
        self
    }

    fn mifir(mut self, mifir: Mifir) -> Self {
        match mifir.decision {
            Some(Decider::Person(code)) => self.mifid2_decision_maker = code,
            Some(Decider::Algo(code)) => self.mifid2_decision_algo = code,
            None => {}
        }
        match mifir.execution {
            Some(Decider::Person(code)) => self.mifid2_execution_trader = code,
            Some(Decider::Algo(code)) => self.mifid2_execution_algo = code,
            None => {}
        }
        self
    }

    fn short_sale(mut self, short_sale: ShortSale) -> Self {
        self.action = "SSHORT".into();
        match short_sale {
            ShortSale::IbLocates => self.short_sale_slot = 0,
            ShortSale::ClearingBroker => self.short_sale_slot = 1,
            ShortSale::OtherBroker { mpid } => {
                self.short_sale_slot = 2;
                self.designated_location = mpid;
            }
            ShortSale::Exempt { reason } => self.exempt_code = reason as i32,
        }
        self
    }

    fn auction(mut self, strategy: AuctionStrategy) -> Self {
        self.auction_strategy = match strategy {
            AuctionStrategy::Match => 1,
            AuctionStrategy::Improve => 2,
            AuctionStrategy::Transparent => 3,
        };
        self
    }

    fn pair_trade(mut self, ratio: f64) -> Self {
        self.hedge_type = "P".into();
        self.hedge_param = ratio.to_string();
        self
    }

    fn trigger(mut self, method: TriggerMethod) -> Self {
        self.trigger_method = match method {
            TriggerMethod::DoubleBidAsk => 1,
            TriggerMethod::Last => 2,
            TriggerMethod::DoubleLast => 3,
            TriggerMethod::BidAsk => 4,
            TriggerMethod::LastOrBidAsk => 7,
        };
        self
    }

    fn ats_reroute(mut self, seconds: i32) -> Self {
        self.post_to_ats = seconds;
        self.not_held = true;
        self
    }

    fn non_guaranteed(mut self) -> Self {
        param(&mut self.smart_combo_routing_params, "NonGuaranteed", 1);
        self
    }
}

/// SmartStrategy (6559), for accounts with unbundled commissions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SmartStrategy {
    HighestRebate = 1,
    PrimaryExchange = 2,
    HighestVolumeWithRebate = 3,
    HighestVolumeLowestFee = 4,
}

/// Order capacity in OptionAcct (6122), which takes precedence over
/// CustomerOrFirm (204, `order.origin`) and Rule80A (47, `order.rule80_a`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Capacity {
    Customer,
    Firm,
    MarketMaker,
    BrokerDealer,
    AwayMarketMaker,
    SpecialistInUnderlying,
    JointBackOffice,
}

impl Capacity {
    fn code(self) -> &'static str {
        match self {
            Self::Customer => "c",
            Self::Firm => "f",
            Self::MarketMaker => "m",
            Self::BrokerDealer => "b",
            Self::AwayMarketMaker => "n",
            Self::SpecialistInUnderlying => "y",
            Self::JointBackOffice => "j",
        }
    }
}

/// HKEX investor identification (8429 BCAN, 8431 CE number).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Hkidr {
    pub short_code: u64,
    pub ce_number: Option<String>,
}

/// The firm side of an ISE facilitation or solicitation order (6281 to
/// 6286, 6390). IB needs FOK time in force and routes it to ISE only.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Facilitation {
    /// ClOrdID of the firm side (6281).
    pub cl_ord_id: String,
    #[serde(default)]
    pub clearing_firm: String,
    #[serde(default)]
    pub clearing_account: String,
    /// "O" open or "C" close (6284).
    pub open_close: String,
    /// The firm's capacity (6285); `Customer` makes a customer/customer cross.
    pub capacity: Capacity,
    /// Share of the order the firm takes, in percent (6286).
    pub percentage: Option<f64>,
    /// Solicitation instead of facilitation (6390); IB needs 500 or more.
    #[serde(default)]
    pub solicitation: bool,
}

/// IB order tags that have no field in the TWS [`Order`]. This is the owned
/// form of [`ib::OrderExtras`] (which borrows, so a `Trade` cannot keep it
/// to rebuild its modifies), plus the tags that builder does not send.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Extras {
    /// ClOrdID of the parent order (6107): bracket, auto-stop, pair trade
    /// and delta-hedge children wait until it fills. Use `Trade::cl_ord_id`.
    pub parent: Option<String>,
    /// Where the decision maker is (142); IB requires it on futures. The
    /// default is `Connect::sender_location_id`.
    pub sender_location_id: Option<String>,
    /// Pre-trade allocation (78/79/80) of a master account order:
    /// `(sub-account, quantity)` pairs.
    pub allocations: Vec<(String, f64)>,
    /// Allocate exactly, without IB's close-first logic (6806).
    pub disable_fa_close_first: bool,
    /// Reject the whole allocation order if an account fails the credit check (6240).
    pub strict_per_account_allocation: bool,
    /// Hedge order of the volatility order `parent` (6460).
    pub delta_hedge: bool,
    /// Currency conversion instead of FX trading (6707, CASH on IDEALPRO).
    pub fx_conversion: bool,
    /// Bond prices include platform fees (6882).
    pub use_net_price: bool,
    /// Avoid dark pools when SMART routing (6595).
    pub no_dark_pools: bool,
    /// Stage the order in the TWS blotter instead of sending it (6406).
    pub staged: bool,
    pub smart_strategy: Option<SmartStrategy>,
    /// Deactivate an algo order at the close (6436); a modify activates it again.
    pub deactivate_on_close: bool,
    /// Volatility orders: `(yyyymmdd, value)` dividends (6458) and interest rates (6459).
    pub dividend_schedule: Vec<(String, f64)>,
    pub interest_schedule: Vec<(String, f64)>,
    /// Volatility orders: reject when the volatility is this far through
    /// the market, in percent (6467) or ticks (6468).
    pub volatility_cap_percent: Option<f64>,
    pub volatility_cap_ticks: Option<f64>,
    pub hkidr: Option<Hkidr>,
    /// SEHK odd lot that only closes a position (8229=CLOSEODD).
    pub close_odd_lot: bool,
    pub capacity: Option<Capacity>,
    /// Symbol suffix (65), for sessions that IB sets up for `55=BRK 65=B`.
    pub symbol_suffix: Option<String>,
    pub facilitation: Option<Facilitation>,
}

fn schedule(s: &[(String, f64)]) -> String {
    s.iter()
        .map(|(d, v)| format!("{d}/{v}"))
        .collect::<Vec<_>>()
        .join(",")
}

impl Extras {
    /// Call an [`ib`] builder with the borrowed form of these tags.
    fn with_ib<R>(&self, build: impl FnOnce(&ib::OrderExtras<'_>) -> R) -> R {
        let allocations: Vec<(&str, f64)> = self
            .allocations
            .iter()
            .map(|(a, q)| (a.as_str(), *q))
            .collect();
        build(&ib::OrderExtras {
            parent_cl_ord_id: self.parent.as_deref(),
            sender_location_id: self.sender_location_id.as_deref(),
            allocations: &allocations,
            disable_fa_close_first: self.disable_fa_close_first,
            strict_per_account_allocation: self.strict_per_account_allocation,
            delta_hedge: self.delta_hedge,
            fx_conversion: self.fx_conversion,
            use_net_price: self.use_net_price,
            no_dark_pools: self.no_dark_pools,
            staged: self.staged,
        })
    }

    /// The tags [`ib::OrderExtras`] has no field for.
    fn push_more(&self, m: &mut Message) {
        if let Some(s) = self.smart_strategy {
            m.push(tags::SMART_STRATEGY, s as i32);
        }
        if self.deactivate_on_close {
            m.push(tags::DEACTIVATE_ON_CLOSE, 1);
        }
        if !self.dividend_schedule.is_empty() {
            m.push(tags::DIVIDEND_SCHEDULE, schedule(&self.dividend_schedule));
        }
        if !self.interest_schedule.is_empty() {
            m.push(tags::INTEREST_SCHEDULE, schedule(&self.interest_schedule));
        }
        if let Some(v) = self.volatility_cap_percent {
            m.push_f64(tags::VOLAT_CAP_PERCENTAGE, v);
        }
        if let Some(v) = self.volatility_cap_ticks {
            m.push_f64(tags::VOLAT_CAP_TICKS, v);
        }
        if let Some(h) = &self.hkidr {
            m.push(tags::HKIDR_SHORT_CODE, h.short_code);
            if let Some(ce) = &h.ce_number {
                m.push(tags::HKIDR_CE_NUMBER, ce);
            }
        }
        if self.close_odd_lot {
            m.push(tags::ADV_REJECT_SUPPRESS_IDS, "CLOSEODD");
        }
        if let Some(c) = self.capacity {
            m.push(tags::OPTION_ACCT, c.code());
        }
        if let Some(s) = &self.symbol_suffix {
            m.push(tags::SYMBOL_SFX, s);
        }
        if let Some(f) = &self.facilitation {
            m.push(tags::X_CROSS_CL_ORD_ID, &f.cl_ord_id);
            for (tag, v) in [
                (tags::X_CROSS_CLEARING_FIRM, &f.clearing_firm),
                (tags::X_CROSS_CLEARING_ACCOUNT, &f.clearing_account),
            ] {
                if !v.is_empty() {
                    m.push(tag, v);
                }
            }
            m.push(tags::X_CROSS_OPEN_CLOSE, &f.open_close)
                .push(tags::X_CROSS_OPTION_ACCT, f.capacity.code());
            if let Some(p) = f.percentage {
                m.push_f64(tags::FACILITATION_PERCENTAGE, p);
            }
            m.push(
                tags::SOLIC_FACIL_INDICATOR,
                if f.solicitation { "SOLIC" } else { "FACIL" },
            );
        }
    }

    /// NewOrderSingle (35=D) of `order` with these tags.
    pub fn new_order(
        &self,
        cl_ord_id: &str,
        contract: &Contract,
        order: &Order,
    ) -> Result<Message, MappingError> {
        let mut m = self.with_ib(|x| ib::new_order_single_with(cl_ord_id, contract, order, x))?;
        self.push_more(&mut m);
        Ok(m)
    }

    /// Option exercise or lapse request (35=D with 6809 and 8012) with these tags.
    pub fn new_exercise(
        &self,
        cl_ord_id: &str,
        contract: &Contract,
        order: &Order,
        kind: ib::ExerciseType,
        revocable: bool,
    ) -> Result<Message, MappingError> {
        let mut m = self.with_ib(|x| {
            ib::option_exercise_with(cl_ord_id, contract, order, kind, revocable, x)
        })?;
        self.push_more(&mut m);
        Ok(m)
    }

    /// NewOrderMultileg (35=AB) of `order` over `legs` with these tags.
    pub fn new_combo(
        &self,
        cl_ord_id: &str,
        contract: &Contract,
        legs: &[Leg],
        order: &Order,
    ) -> Result<Message, MappingError> {
        let ib_legs: Vec<ib::Leg<'_>> = legs
            .iter()
            .map(|l| ib::Leg {
                contract: &l.contract,
                ratio: l.ratio,
                action: if matches!(l.short_sale, Some(ShortSale::Exempt { .. }) | None) {
                    match l.side {
                        Side::Buy => "BUY",
                        Side::Sell => "SELL",
                    }
                } else {
                    "SSHORT"
                },
                open_close: &l.open_close,
            })
            .collect();
        let mut m = ib::new_order_multileg(cl_ord_id, contract, &ib_legs, order)?;
        let any_locate = legs.iter().any(|l| {
            l.short_sale
                .as_ref()
                .is_some_and(|s| !matches!(s, ShortSale::Exempt { .. }))
        });
        let any_clearing = legs.iter().any(|l| !l.clearing_firm.is_empty());
        // ib::new_order_multileg writes each leg from LegSymbol (600) to
        // LegRefID (654); IB's per-leg tags go after 654 so they stay in
        // that leg's group. Walk backwards so earlier indexes stay valid.
        let starts: Vec<usize> = m
            .fields
            .iter()
            .enumerate()
            .filter(|(_, (t, _))| *t == tags::LEG_SYMBOL)
            .map(|(i, _)| i)
            .collect();
        for (leg, start) in legs.iter().zip(&starts).rev() {
            let end = m.fields[*start..]
                .iter()
                .position(|(t, _)| *t == tags::LEG_REF_ID)
                .map_or(m.fields.len(), |p| start + p + 1);
            let mut extra: Vec<(u32, String)> = Vec::new();
            // IB: when one leg is a short sale, every leg carries 6215 and
            // 6216, empty on the legs that are not short.
            if any_locate {
                let (reqd, broker) = match &leg.short_sale {
                    Some(ShortSale::IbLocates) => ("Y", String::new()),
                    Some(ShortSale::ClearingBroker) => ("N", String::new()),
                    Some(ShortSale::OtherBroker { mpid }) => ("N", mpid.clone()),
                    _ => ("", String::new()),
                };
                extra.push((tags::LEG_LOCATE_REQD, reqd.into()));
                extra.push((tags::LEG_LOCATE_BROKER, broker));
            }
            if let Some(ShortSale::Exempt { reason }) = &leg.short_sale {
                if let Some(side) = m.fields[*start..end]
                    .iter_mut()
                    .find(|(t, _)| *t == tags::LEG_SIDE)
                {
                    side.1 = "6".into();
                }
                extra.push((
                    tags::LEG_SHORT_SALE_EXEMPTION_REASON,
                    (*reason as i32).to_string(),
                ));
            }
            // IB: LegClearingFirm is empty on every leg but the stock legs.
            if any_clearing {
                extra.push((tags::LEG_CLEARING_FIRM, leg.clearing_firm.clone()));
            }
            if let Some((open_close, side)) = &leg.cross {
                extra.push((tags::SPRD_CROSS_OPEN_CLOSE, open_close.clone()));
                extra.push((
                    tags::SPRD_CROSS_SIDE,
                    match side {
                        Side::Buy => "1",
                        Side::Sell => "2",
                    }
                    .into(),
                ));
            }
            m.fields.splice(end..end, extra);
        }
        let rule = legs.iter().find_map(|l| match l.short_sale {
            Some(ShortSale::ClearingBroker) => Some(1),
            Some(ShortSale::OtherBroker { .. }) => Some(2),
            _ => None,
        });
        if let Some(rule) = rule {
            m.push(tags::SHORT_SALE_RULE, rule);
        }
        self.with_ib(|x| ib::add_extras(&mut m, x));
        self.push_more(&mut m);
        Ok(m)
    }
}

/// One leg of a combo for `Orders::place_combo`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Leg {
    pub contract: Contract,
    pub side: Side,
    pub ratio: f64,
    /// LegPositionEffect: "O" open (the default when empty) or "C" close.
    #[serde(default)]
    pub open_close: String,
    /// A short stock leg (624=5 with 6215/6216, or 624=6 with 1689).
    pub short_sale: Option<ShortSale>,
    /// Clearing firm of a stock leg (6680).
    #[serde(default)]
    pub clearing_firm: String,
    /// The facilitation side of this leg of an ISE spread cross: position
    /// effect (6396) and side (6401, opposite to the leg's side).
    pub cross: Option<(String, Side)>,
}

impl Leg {
    pub fn new(contract: Contract, side: Side, ratio: f64) -> Leg {
        Leg {
            contract,
            side,
            ratio,
            open_close: String::new(),
            short_sale: None,
            clearing_firm: String::new(),
            cross: None,
        }
    }
}
