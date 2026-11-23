//! Market data beyond quotes: order books, tick-by-tick data, five-second
//! bars and option calculations.

use super::history::{BarStream, WhatToShow, historical_ticks, tick_time};
use super::route::Route;
use super::{Market, Quote, QuoteStream};
use crate::ib::{Error, Result};
use chrono::{DateTime, Utc};
use ibkit_tws::Incoming;
use ibkit_tws::decode::OptionComputation;
use ibkit_tws::types::{Contract, TagValue};
use serde::{Deserialize, Serialize};

/// Option greeks as TWS computes them. A value that TWS did not compute is
/// `None`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Greeks {
    pub implied_vol: Option<f64>,
    pub delta: Option<f64>,
    pub gamma: Option<f64>,
    pub vega: Option<f64>,
    pub theta: Option<f64>,
    /// The option price of the model.
    pub option_price: Option<f64>,
    pub underlying_price: Option<f64>,
    /// The present value of the dividends that the underlying pays before
    /// expiry.
    pub dividends_pv: Option<f64>,
}

impl From<OptionComputation> for Greeks {
    fn from(c: OptionComputation) -> Greeks {
        Greeks {
            implied_vol: c.implied_vol,
            delta: c.delta,
            gamma: c.gamma,
            vega: c.vega,
            theta: c.theta,
            option_price: c.opt_price,
            underlying_price: c.und_price,
            dividends_pv: c.pv_dividend,
        }
    }
}

/// Extra market data for [`Market::stream_with`]: the generic ticks that IB
/// documents (the "Available Tick Types" of the TWS API docs, old and new;
/// the Excel RTD reference for 221; IB's request sample `"233,236,258"`
/// for 258, fundamental ratios; `TestJavaClient`'s list). Each one fills fields of
/// [`crate::Quote`] that are `None` without it; the field docs name the
/// generic tick. News headlines (generic tick 292) are a stream of their
/// own: [`crate::News::ticks`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum GenericTick {
    /// 100: `call_volume` and `put_volume` of the options on the contract.
    OptionVolume,
    /// 101: `call_open_interest` and `put_open_interest`.
    OptionOpenInterest,
    /// 104: `historical_vol`, the 30-day historical volatility.
    HistoricalVolatility,
    /// 105: `average_option_volume`.
    AverageOptionVolume,
    /// 106: `implied_vol`, the 30-day implied volatility of the options.
    OptionImpliedVolatility,
    /// 162: `index_future_premium`.
    IndexFuturePremium,
    /// 165: the 13, 26 and 52-week lows and highs and `average_volume`.
    MiscellaneousStats,
    /// 221: `creditman_mark_price` (IB: not currently available).
    CreditmanMarkPrice,
    /// 225: `auction_volume`, `auction_price`, `auction_imbalance` and
    /// `regulatory_imbalance`.
    AuctionValues,
    /// 232: `mark_price`.
    MarkPrice,
    /// 233: `rt_volume`, the time and sales feed.
    RtVolume,
    /// 236: `shortable` and `shortable_shares`.
    Shortable,
    /// 258: `fundamental_ratios`.
    FundamentalRatios,
    /// 293: `trade_count`, trades today.
    TradeCount,
    /// 294: `trade_rate`, trades per minute.
    TradeRate,
    /// 295: `volume_rate`, shares per minute.
    VolumeRate,
    /// 318: `last_rth_trade`.
    LastRthTrade,
    /// 375: `rt_trade_volume`, time and sales without unreportable trades.
    RtTradeVolume,
    /// 411: `rt_historical_vol`.
    RtHistoricalVolatility,
    /// 456: `dividends`.
    IbDividends,
    /// 460: `bond_factor_multiplier`.
    BondFactorMultiplier,
    /// 576: `etf_nav_bid` and `etf_nav_ask`.
    EtfNavBidAsk,
    /// 577: `etf_nav_last`.
    EtfNavLast,
    /// 578: `etf_nav_close` and `etf_nav_prior_close`.
    EtfNavClose,
    /// 586: `estimated_ipo_midpoint` and `final_ipo_last`.
    IpoPrices,
    /// 588: `futures_open_interest`.
    FuturesOpenInterest,
    /// 595: the short-term volumes of 3, 5 and 10 minutes.
    ShortTermVolume,
    /// 614: `etf_nav_high` and `etf_nav_low`.
    EtfNavHighLow,
    /// 619: `creditman_slow_mark_price`.
    CreditmanSlowMarkPrice,
    /// 623: `etf_frozen_nav_last`.
    EtfFrozenNavLast,
    /// 787: the odd-lot quote (server version 225 or newer).
    OddLot,
}

impl GenericTick {
    fn as_tws(self) -> u16 {
        match self {
            Self::OptionVolume => 100,
            Self::OptionOpenInterest => 101,
            Self::HistoricalVolatility => 104,
            Self::AverageOptionVolume => 105,
            Self::OptionImpliedVolatility => 106,
            Self::IndexFuturePremium => 162,
            Self::MiscellaneousStats => 165,
            Self::CreditmanMarkPrice => 221,
            Self::AuctionValues => 225,
            Self::MarkPrice => 232,
            Self::RtVolume => 233,
            Self::Shortable => 236,
            Self::FundamentalRatios => 258,
            Self::TradeCount => 293,
            Self::TradeRate => 294,
            Self::VolumeRate => 295,
            Self::LastRthTrade => 318,
            Self::RtTradeVolume => 375,
            Self::RtHistoricalVolatility => 411,
            Self::IbDividends => 456,
            Self::BondFactorMultiplier => 460,
            Self::EtfNavBidAsk => 576,
            Self::EtfNavLast => 577,
            Self::EtfNavClose => 578,
            Self::IpoPrices => 586,
            Self::FuturesOpenInterest => 588,
            Self::ShortTermVolume => 595,
            Self::EtfNavHighLow => 614,
            Self::CreditmanSlowMarkPrice => 619,
            Self::EtfFrozenNavLast => 623,
            Self::OddLot => 787,
        }
    }
}

/// Options of [`Market::stream_with`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct QuoteOptions {
    pub generic_ticks: Vec<GenericTick>,
    /// Send only the generic ticks, without bid, ask, last and the other
    /// default ticks (TWS's `mdoff`), for example for the futures open
    /// interest alone.
    pub generic_only: bool,
    /// TWS's `mktDataOptions` (IB: "internal use only").
    pub options: Vec<TagValue>,
}

/// Options of [`Market::quote_with`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SnapshotOptions {
    /// A regulatory snapshot: the current NBBO of a US stock or option
    /// computed from every exchange, for a login without the streaming
    /// subscription. ibkit sends it with `snapshot` set too, as ib_async's
    /// `reqTickers` does, so TWS ends it with `tickSnapshotEnd` (IB's
    /// samples set only `regulatorySnapshot`). **IB charges 0.01 USD for each one** and, when a
    /// month's snapshots cost as much as the exchange's subscription,
    /// subscribes the login to it for that month. Not available for paper
    /// accounts; TWS allows one per minute.
    pub regulatory: bool,
    /// TWS's `mktDataOptions` (IB: "internal use only").
    pub options: Vec<TagValue>,
}

/// Which tick-by-tick data to stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TickKind {
    /// Trades that count for the last price.
    Last,
    /// Every trade, also those outside the last price (odd lots, ...).
    AllLast,
    BidAsk,
    MidPoint,
}

impl TickKind {
    fn as_tws(self) -> &'static str {
        match self {
            Self::Last => "Last",
            Self::AllLast => "AllLast",
            Self::BidAsk => "BidAsk",
            Self::MidPoint => "MidPoint",
        }
    }
}

/// One tick: a trade, a quote or a midpoint.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "type")]
pub enum Tick {
    #[serde(rename_all = "camelCase")]
    Last {
        time: DateTime<Utc>,
        price: f64,
        size: f64,
        exchange: String,
        special_conditions: String,
        /// The price is outside the limit price band.
        past_limit: bool,
        /// The trade is not reported to the tape.
        unreported: bool,
    },
    #[serde(rename_all = "camelCase")]
    BidAsk {
        time: DateTime<Utc>,
        bid: f64,
        ask: f64,
        bid_size: f64,
        ask_size: f64,
        /// The bid is below the day's low.
        bid_past_low: bool,
        /// The ask is above the day's high.
        ask_past_high: bool,
    },
    #[serde(rename_all = "camelCase")]
    MidPoint { time: DateTime<Utc>, price: f64 },
}

/// One price level of an order book.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DepthLevel {
    pub price: f64,
    pub size: f64,
    /// The market maker of a level 2 book (not SMART depth).
    pub market_maker: Option<String>,
    /// The exchange of a SMART depth level.
    pub exchange: Option<String>,
}

/// Bids and asks, best first.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrderBook {
    pub bids: Vec<DepthLevel>,
    pub asks: Vec<DepthLevel>,
}

/// An exchange that offers market depth; see [`Market::depth_exchanges`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DepthExchange {
    pub exchange: String,
    pub sec_type: String,
    pub listing_exchange: Option<String>,
    /// `Deep` (price levels) or `Deep2` (with market makers).
    pub service_data_type: String,
    /// The aggregation group of the exchange, when it has one.
    pub agg_group: Option<i32>,
}

impl Market<'_> {
    /// Stream `contract`'s quote with extra data, such as option volume or
    /// the shortable shares. [`Market::stream`] is the same with none.
    pub fn stream_with(&self, contract: &Contract, options: &QuoteOptions) -> Result<QuoteStream> {
        let ticks: Vec<String> = options
            .generic_only
            .then(|| "mdoff".to_string())
            .into_iter()
            .chain(options.generic_ticks.iter().map(|t| t.as_tws().to_string()))
            .collect();
        let events = self.ib.events();
        let (req_id, ticker) =
            self.ib
                .subscribe_quotes(contract, &ticks.join(","), &options.options)?;
        Ok(QuoteStream {
            ib: self.ib.clone(),
            req_id,
            ticker,
            events,
            open: true,
        })
    }

    /// One snapshot of `contract`'s quote, with the options of a market
    /// data snapshot; see [`SnapshotOptions::regulatory`] for what IB
    /// charges. [`Market::quote`] is the same with none.
    pub async fn quote_with(
        &self,
        contract: &Contract,
        options: &SnapshotOptions,
    ) -> Result<Quote> {
        Ok(Quote::of(
            &self
                .ib
                .quote_snapshot(contract, options.regulatory, &options.options)
                .await?,
        ))
    }

    /// Stream `contract`'s order book.
    pub fn depth(&self, contract: &Contract, options: &DepthOptions) -> Result<DepthStream> {
        let DepthOptions { rows, smart, .. } = *options;
        if rows == 0 {
            return Err(Error::Invalid(
                "the order book request asked for 0 rows, but a book needs at least one level; give 1 or more rows (default 5)".into(),
            ));
        }
        let described = super::describe(contract);
        let contract = contract.clone();
        let tws_options = options.options.clone();
        let route = Route::open(
            self.ib,
            move |c, id| c.req_mkt_depth(id, &contract, rows as i32, smart, &tws_options),
            Some(Box::new(move |c, id| c.cancel_mkt_depth(id, smart))),
        )?;
        Ok(DepthStream {
            route,
            contract: described,
            book: OrderBook::default(),
        })
    }

    /// The exchanges that offer market depth.
    pub async fn depth_exchanges(&self) -> Result<Vec<DepthExchange>> {
        Ok(self
            .ib
            .req_mkt_depth_exchanges()
            .await?
            .into_iter()
            .map(|d| DepthExchange {
                exchange: d.exchange,
                sec_type: d.sec_type,
                listing_exchange: (!d.listing_exch.is_empty()).then_some(d.listing_exch),
                service_data_type: d.service_data_type,
                agg_group: (d.agg_group != i32::MAX).then_some(d.agg_group),
            })
            .collect())
    }

    /// Stream every trade, quote or midpoint change of `contract`, as TWS
    /// sends them.
    pub fn ticks(
        &self,
        contract: &Contract,
        kind: TickKind,
        options: &TickOptions,
    ) -> Result<TickStream> {
        let TickOptions {
            ignore_size,
            history_ticks,
        } = *options;
        if history_ticks > 1000 {
            return Err(Error::Invalid(format!(
                "the tick stream asked for {history_ticks} historical ticks first, but TWS sends at most 1000; give 0 to 1000"
            )));
        }
        let contract = contract.clone();
        let route = Route::open(
            self.ib,
            move |c, id| {
                c.req_tick_by_tick_data(
                    id,
                    &contract,
                    kind.as_tws(),
                    history_ticks as i32,
                    ignore_size,
                )
            },
            Some(Box::new(|c, id| c.cancel_tick_by_tick_data(id))),
        )?;
        Ok(TickStream {
            route,
            queue: std::collections::VecDeque::new(),
        })
    }

    /// Stream five-second bars of `contract`.
    pub fn bars(&self, contract: &Contract, options: &RealTimeBarOptions) -> Result<BarStream> {
        let RealTimeBarOptions {
            what_to_show,
            use_rth,
            ..
        } = *options;
        let bar_options = options.options.clone();
        if !matches!(
            what_to_show,
            WhatToShow::Trades | WhatToShow::Midpoint | WhatToShow::Bid | WhatToShow::Ask
        ) {
            return Err(Error::Invalid(format!(
                "the five-second bars request asked for {what_to_show:?}, but these bars are Trades, Midpoint, Bid or Ask; give one of them, or request historical bars for other data"
            )));
        }
        let contract = contract.clone();
        // TWS has five-second real time bars only.
        let route = Route::open(
            self.ib,
            move |c, id| {
                c.req_real_time_bars(
                    id,
                    &contract,
                    5,
                    what_to_show.as_tws(),
                    use_rth,
                    &bar_options,
                )
            },
            Some(Box::new(|c, id| c.cancel_real_time_bars(id))),
        )?;
        Ok(BarStream::new(route))
    }

    /// The implied volatility and greeks of `option` at `option_price` when
    /// the underlying is at `underlying_price`. `options` are TWS's
    /// `impliedVolatilityOptions` (IB: "reserved for future use, must be
    /// blank").
    pub async fn implied_volatility(
        &self,
        option: &Contract,
        option_price: f64,
        underlying_price: f64,
        options: &[TagValue],
    ) -> Result<Greeks> {
        let contract = option.clone();
        let options = options.to_vec();
        let route = Route::open(
            self.ib,
            move |c, id| {
                c.calculate_implied_volatility(
                    id,
                    &contract,
                    option_price,
                    underlying_price,
                    &options,
                )
            },
            Some(Box::new(|c, id| c.cancel_calculate_implied_volatility(id))),
        )?;
        let req_id = route.req_id;
        let greeks = route
            .answer("the implied volatility", |m| match m {
                Incoming::TickOptionComputation { computation, .. } => Some(computation.into()),
                _ => None,
            })
            .await?;
        // TWS computes until the calculation is cancelled.
        let _ = self.ib.client().cancel_calculate_implied_volatility(req_id);
        Ok(greeks)
    }

    /// The price and greeks of `option` at `volatility` when the underlying
    /// is at `underlying_price`. `options` are TWS's `optionPriceOptions`
    /// (IB: "reserved for future use, must be blank").
    pub async fn option_price(
        &self,
        option: &Contract,
        volatility: f64,
        underlying_price: f64,
        options: &[TagValue],
    ) -> Result<Greeks> {
        let contract = option.clone();
        let options = options.to_vec();
        let route = Route::open(
            self.ib,
            move |c, id| {
                c.calculate_option_price(id, &contract, volatility, underlying_price, &options)
            },
            Some(Box::new(|c, id| c.cancel_calculate_option_price(id))),
        )?;
        let req_id = route.req_id;
        let greeks = route
            .answer("the option price", |m| match m {
                Incoming::TickOptionComputation { computation, .. } => Some(computation.into()),
                _ => None,
            })
            .await?;
        // TWS computes until the calculation is cancelled.
        let _ = self.ib.client().cancel_calculate_option_price(req_id);
        Ok(greeks)
    }
}

/// Options of [`Market::depth`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DepthOptions {
    /// How many levels on each side (default 5).
    pub rows: u32,
    /// Aggregate the depth of every exchange that SMART routes to (default
    /// false: the depth of the contract's exchange).
    pub smart: bool,
    /// TWS's `mktDepthOptions` (IB: "internal use only").
    pub options: Vec<TagValue>,
}

impl Default for DepthOptions {
    fn default() -> Self {
        Self {
            rows: 5,
            smart: false,
            options: Vec::new(),
        }
    }
}

/// The order book of one contract as it changes; see [`Market::depth`].
/// Dropping the stream cancels the subscription.
#[derive(Debug)]
pub struct DepthStream {
    route: Route,
    /// The contract, described for [`Error::MarketDataRerouted`].
    contract: String,
    book: OrderBook,
}

impl DepthStream {
    /// The book now, without waiting.
    pub fn latest(&self) -> &OrderBook {
        &self.book
    }

    /// The book after its next change. A reader that falls behind gets
    /// the book after every change that has arrived. `None` after
    /// [`DepthStream::close`]; an error when TWS refuses the subscription,
    /// when it has depth only for the underlying of a CFD
    /// ([`Error::MarketDataRerouted`]) or when the connection closes. The
    /// stream ends after an error.
    pub async fn next(&mut self) -> Option<Result<OrderBook>> {
        const WHAT: &str = "the order book stream";
        let mut msg = self.route.next(WHAT).await?;
        let mut changed = false;
        loop {
            match msg {
                Ok(Incoming::RerouteMktDepthReq {
                    con_id, exchange, ..
                }) => {
                    self.close();
                    return Some(Err(Error::MarketDataRerouted {
                        what: "market depth",
                        contract: self.contract.clone(),
                        con_id,
                        exchange,
                    }));
                }
                Ok(m) => changed |= self.apply(m),
                Err(e) => return Some(Err(e)),
            }
            msg = match self.route.try_next(WHAT) {
                Some(m) => m,
                None if changed => return Some(Ok(self.book.clone())),
                None => self.route.next(WHAT).await?,
            };
        }
    }

    /// Apply one message; true when the book changed.
    fn apply(&mut self, msg: Incoming) -> bool {
        let (position, operation, side, price, size, maker) = match msg {
            Incoming::UpdateMktDepth {
                position,
                operation,
                side,
                price,
                size,
                ..
            } => (position, operation, side, price, size, None),
            Incoming::UpdateMktDepthL2 {
                position,
                market_maker,
                operation,
                side,
                price,
                size,
                is_smart_depth,
                ..
            } => (
                position,
                operation,
                side,
                price,
                size,
                (!market_maker.is_empty()).then_some((market_maker, is_smart_depth)),
            ),
            // Error 317: TWS reset the book and sends it again.
            Incoming::Error(_) => {
                self.book = OrderBook::default();
                return true;
            }
            _ => return false,
        };
        let (market_maker, exchange) = match maker {
            Some((name, true)) => (None, Some(name)),
            Some((name, false)) => (Some(name), None),
            None => (None, None),
        };
        let level = DepthLevel {
            price,
            size,
            market_maker,
            exchange,
        };
        let rows = if side == 1 {
            &mut self.book.bids
        } else {
            &mut self.book.asks
        };
        let at = usize::try_from(position).unwrap_or(usize::MAX);
        // An insert or a delete moves the rows below it.
        match operation {
            0 => rows.insert(at.min(rows.len()), level),
            1 if at < rows.len() => rows[at] = level,
            1 => rows.push(level),
            2 if at < rows.len() => {
                rows.remove(at);
            }
            _ => return false,
        }
        true
    }

    /// Cancel the subscription. Dropping the stream does the same.
    pub fn close(&mut self) {
        self.route.close();
    }
}

/// Options of [`Market::ticks`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TickOptions {
    /// Leave out bid/ask ticks that change only the size (default false).
    pub ignore_size: bool,
    /// How many of the last ticks TWS sends before the live ones, 0 to
    /// 1000 (TWS's `numberOfTicks`; default 0). IB: "historical tick data
    /// is first returned via one of the Historical Time and Sales EWrapper
    /// methods".
    pub history_ticks: u32,
}

/// Every tick of one subscription, in order; see [`Market::ticks`].
/// Dropping the stream cancels the subscription.
#[derive(Debug)]
pub struct TickStream {
    route: Route,
    /// Historical ticks that TWS sent in one message, not yet read.
    queue: std::collections::VecDeque<Tick>,
}

impl TickStream {
    /// The next tick: first the historical ticks of
    /// [`TickOptions::history_ticks`], then the live ones. `None` after
    /// [`TickStream::close`]; an error when TWS refuses the subscription or
    /// the connection closes. The stream ends after an error.
    pub async fn next(&mut self) -> Option<Result<Tick>> {
        loop {
            if let Some(tick) = self.queue.pop_front() {
                return Some(Ok(tick));
            }
            let tick = match self.route.next("the tick stream").await? {
                Ok(
                    m @ (Incoming::HistoricalTicks { .. }
                    | Incoming::HistoricalTicksBidAsk { .. }
                    | Incoming::HistoricalTicksLast { .. }),
                ) => match historical_ticks(m) {
                    Ok(ticks) => {
                        self.queue.extend(ticks);
                        continue;
                    }
                    Err(e) => Err(e),
                },
                Ok(Incoming::TickByTickAllLast {
                    time,
                    price,
                    size,
                    attrib,
                    exchange,
                    special_conditions,
                    ..
                }) => tick_time(time).map(|time| Tick::Last {
                    time,
                    price,
                    size,
                    exchange,
                    special_conditions,
                    past_limit: attrib.past_limit,
                    unreported: attrib.unreported,
                }),
                Ok(Incoming::TickByTickBidAsk {
                    time,
                    bid_price,
                    ask_price,
                    bid_size,
                    ask_size,
                    attrib,
                    ..
                }) => tick_time(time).map(|time| Tick::BidAsk {
                    time,
                    bid: bid_price,
                    ask: ask_price,
                    bid_size,
                    ask_size,
                    bid_past_low: attrib.bid_past_low,
                    ask_past_high: attrib.ask_past_high,
                }),
                Ok(Incoming::TickByTickMidPoint {
                    time, mid_point, ..
                }) => tick_time(time).map(|time| Tick::MidPoint {
                    time,
                    price: mid_point,
                }),
                Ok(_) => continue,
                Err(e) => Err(e),
            };
            if tick.is_err() {
                self.close();
            }
            return Some(tick);
        }
    }

    /// Cancel the subscription. Dropping the stream does the same.
    pub fn close(&mut self) {
        self.queue.clear();
        self.route.close();
    }
}

/// Options of [`Market::bars`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RealTimeBarOptions {
    /// [`WhatToShow::Trades`] (the default), `Midpoint`, `Bid` or `Ask`.
    pub what_to_show: WhatToShow,
    /// Only bars from regular trading hours (default false: all hours).
    pub use_rth: bool,
    /// TWS's `realTimeBarsOptions` (IB: "for internal use").
    pub options: Vec<TagValue>,
}
