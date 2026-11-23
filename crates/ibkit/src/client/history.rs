//! Historical data: bars, bars kept up to date, the trading schedule,
//! ticks, the earliest data point and price histograms.

use super::market::Tick;
use super::route::{Route, into_future};
use crate::ib::{Error, IB, Result};
use chrono::{DateTime, NaiveDate, NaiveDateTime, NaiveTime, TimeZone, Utc};
use ibkit_tws::Incoming;
use ibkit_tws::types::{BarData, Contract, HistogramData, RealTimeBar, TagValue};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

/// How far back a request reaches from its end time.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Period {
    Seconds(u32),
    Days(u32),
    Weeks(u32),
    Months(u32),
    Years(u32),
}

impl Period {
    /// The count and the unit letter of the TWS duration ("5 D").
    fn parts(self) -> Result<(u32, char)> {
        let (n, unit) = match self {
            Self::Seconds(n) => (n, 'S'),
            Self::Days(n) => (n, 'D'),
            Self::Weeks(n) => (n, 'W'),
            Self::Months(n) => (n, 'M'),
            Self::Years(n) => (n, 'Y'),
        };
        if n == 0 {
            return Err(Error::Invalid(format!(
                "the period {self:?} has a count of 0; give a count of 1 or more, for example 5 days"
            )));
        }
        Ok((n, unit))
    }
}

/// The length of one bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BarSize {
    Sec1,
    Sec5,
    Sec10,
    Sec15,
    Sec30,
    Min1,
    Min2,
    Min3,
    Min5,
    Min10,
    Min15,
    Min20,
    Min30,
    Hour1,
    Hour2,
    Hour3,
    Hour4,
    Hour8,
    Day,
    Week,
    Month,
}

impl BarSize {
    fn as_tws(self) -> &'static str {
        match self {
            Self::Sec1 => "1 secs",
            Self::Sec5 => "5 secs",
            Self::Sec10 => "10 secs",
            Self::Sec15 => "15 secs",
            Self::Sec30 => "30 secs",
            Self::Min1 => "1 min",
            Self::Min2 => "2 mins",
            Self::Min3 => "3 mins",
            Self::Min5 => "5 mins",
            Self::Min10 => "10 mins",
            Self::Min15 => "15 mins",
            Self::Min20 => "20 mins",
            Self::Min30 => "30 mins",
            Self::Hour1 => "1 hour",
            Self::Hour2 => "2 hours",
            Self::Hour3 => "3 hours",
            Self::Hour4 => "4 hours",
            Self::Hour8 => "8 hours",
            Self::Day => "1 day",
            Self::Week => "1 week",
            Self::Month => "1 month",
        }
    }
}

/// Which prices the bars or ticks are made of.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WhatToShow {
    #[default]
    Trades,
    Midpoint,
    Bid,
    Ask,
    BidAsk,
    /// Trades adjusted for splits and dividends.
    AdjustedLast,
    HistoricalVolatility,
    OptionImpliedVolatility,
    RebateRate,
    FeeRate,
    YieldBid,
    YieldAsk,
    YieldBidAsk,
    YieldLast,
    /// Aggregated trades, for crypto.
    AggTrades,
}

impl WhatToShow {
    pub(crate) fn as_tws(self) -> &'static str {
        match self {
            Self::Trades => "TRADES",
            Self::Midpoint => "MIDPOINT",
            Self::Bid => "BID",
            Self::Ask => "ASK",
            Self::BidAsk => "BID_ASK",
            Self::AdjustedLast => "ADJUSTED_LAST",
            Self::HistoricalVolatility => "HISTORICAL_VOLATILITY",
            Self::OptionImpliedVolatility => "OPTION_IMPLIED_VOLATILITY",
            Self::RebateRate => "REBATE_RATE",
            Self::FeeRate => "FEE_RATE",
            Self::YieldBid => "YIELD_BID",
            Self::YieldAsk => "YIELD_ASK",
            Self::YieldBidAsk => "YIELD_BID_ASK",
            Self::YieldLast => "YIELD_LAST",
            Self::AggTrades => "AGGTRADES",
        }
    }
}

/// One bar. Values that TWS does not send for the kind of data (volume of
/// midpoint bars, for example) are `None`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Bar {
    /// The start of the bar. TWS gives daily and longer bars as a trading
    /// date without a time zone; their time is midnight UTC of that date,
    /// so `time.date_naive()` is the trading date.
    pub time: DateTime<Utc>,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: Option<f64>,
    /// The volume-weighted average price.
    pub wap: Option<f64>,
    /// The number of trades.
    pub count: Option<i32>,
}

impl Bar {
    fn of(b: BarData) -> Result<Bar> {
        Ok(Bar {
            time: tws_time(&b.date)?,
            open: b.open,
            high: b.high,
            low: b.low,
            close: b.close,
            // TWS sends -1 where a value does not apply.
            volume: (0.0..f64::MAX).contains(&b.volume).then_some(b.volume),
            wap: (0.0..f64::MAX).contains(&b.average).then_some(b.average),
            count: (0..i32::MAX).contains(&b.bar_count).then_some(b.bar_count),
        })
    }

    pub(crate) fn real_time(b: RealTimeBar) -> Result<Bar> {
        Ok(Bar {
            time: DateTime::from_timestamp(b.time, 0).ok_or_else(|| bad_time(&b.time))?,
            open: b.open,
            high: b.high,
            low: b.low,
            close: b.close,
            volume: (0.0..f64::MAX).contains(&b.volume).then_some(b.volume),
            wap: (0.0..f64::MAX).contains(&b.wap).then_some(b.wap),
            count: (0..i32::MAX).contains(&b.count).then_some(b.count),
        })
    }
}

fn bad_time(time: &dyn std::fmt::Debug) -> Error {
    Error::Invalid(format!(
        "TWS sent the time {time:?}, which is neither a yyyymmdd date nor seconds since the epoch; report it to ibkit with your TWS version"
    ))
}

/// A time as TWS sends it with formatDate 2: seconds since the epoch, or
/// yyyymmdd for daily and longer bars (midnight UTC of that date).
fn tws_time(s: &str) -> Result<DateTime<Utc>> {
    let time = if s.len() == 8 {
        NaiveDate::parse_from_str(s, "%Y%m%d")
            .ok()
            .map(|d| d.and_time(NaiveTime::MIN).and_utc())
    } else {
        s.parse().ok().and_then(|t| DateTime::from_timestamp(t, 0))
    };
    time.ok_or_else(|| bad_time(&s))
}

pub(crate) fn tick_time(t: i64) -> Result<DateTime<Utc>> {
    DateTime::from_timestamp(t, 0).ok_or_else(|| bad_time(&t))
}

/// An end time for TWS: UTC as yyyymmdd-hh:mm:ss; empty means now.
fn tws_end(end: Option<DateTime<Utc>>) -> String {
    end.map(|t| t.format("%Y%m%d-%H:%M:%S").to_string())
        .unwrap_or_default()
}

/// The trading sessions of a contract; see [`History::schedule`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Schedule {
    /// The exchange's time zone, such as `US/Eastern`.
    pub time_zone: String,
    pub sessions: Vec<Session>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    /// The trading date that the session belongs to.
    pub date: NaiveDate,
    pub start: DateTime<Utc>,
    pub end: DateTime<Utc>,
}

/// Historical data; see [`crate::Client::history`].
#[derive(Clone, Copy, Debug)]
pub struct History<'a> {
    pub(super) ib: &'a IB,
}

impl History<'_> {
    /// Bars of `contract` over `period`, ending now. Set the data, the end
    /// time and regular trading hours on the returned request, then await
    /// it.
    pub fn bars(&self, contract: &Contract, period: Period, bar_size: BarSize) -> BarsRequest {
        BarsRequest {
            ib: self.ib.clone(),
            contract: contract.clone(),
            period,
            bar_size,
            what_to_show: WhatToShow::Trades,
            end: None,
            use_rth: false,
            options: Vec::new(),
        }
    }

    /// Bars of `contract` over `period` up to now, then kept up to date:
    /// the stream yields the bars, then each update. TWS updates the
    /// current bar until it closes, so a bar with the same time as the one
    /// before replaces it.
    pub fn stream(
        &self,
        contract: &Contract,
        period: Period,
        bar_size: BarSize,
        options: &BarStreamOptions,
    ) -> Result<BarStream> {
        let duration = format_period(period)?;
        let BarStreamOptions {
            what_to_show,
            use_rth,
            ..
        } = *options;
        let chart_options = options.options.clone();
        let contract = contract.clone();
        // TWS keeps bars up to date only for a request that ends now
        // (an empty end time).
        let route = Route::open(
            self.ib,
            move |c, id| {
                c.req_historical_data(
                    id,
                    &contract,
                    "",
                    &duration,
                    bar_size.as_tws(),
                    what_to_show.as_tws(),
                    use_rth,
                    2,
                    true,
                    &chart_options,
                )
            },
            Some(Box::new(|c, id| c.cancel_historical_data(id))),
        )?;
        Ok(BarStream::new(route))
    }

    /// The trading sessions of `contract` over `period`, ending now.
    pub fn schedule(&self, contract: &Contract, period: Period) -> ScheduleRequest {
        ScheduleRequest {
            ib: self.ib.clone(),
            contract: contract.clone(),
            period,
            end: None,
            use_rth: false,
        }
    }

    /// Up to 1000 ticks of `contract` before now: trades
    /// ([`WhatToShow::Trades`], as [`Tick::Last`]), quotes
    /// ([`WhatToShow::BidAsk`]) or midpoints ([`WhatToShow::Midpoint`]).
    pub fn ticks(&self, contract: &Contract, what_to_show: WhatToShow) -> TicksRequest {
        TicksRequest {
            ib: self.ib.clone(),
            contract: contract.clone(),
            what_to_show,
            start: None,
            end: None,
            count: 1000,
            use_rth: false,
            ignore_size: false,
            options: Vec::new(),
        }
    }

    /// The time of the earliest data that IB has for `contract`.
    pub async fn earliest(
        &self,
        contract: &Contract,
        what_to_show: WhatToShow,
        use_rth: bool,
    ) -> Result<DateTime<Utc>> {
        let contract = contract.clone();
        let route = Route::open(
            self.ib,
            move |c, id| c.req_head_time_stamp(id, &contract, what_to_show.as_tws(), use_rth, 2),
            Some(Box::new(|c, id| c.cancel_head_time_stamp(id))),
        )?;
        let head = route
            .answer("the earliest data point", |m| match m {
                Incoming::HeadTimestamp { head_timestamp, .. } => Some(head_timestamp),
                _ => None,
            })
            .await?;
        tws_time(&head)
    }

    /// How many trades `contract` had at each price over `period` (days
    /// or longer), ending now.
    pub async fn histogram(
        &self,
        contract: &Contract,
        period: Period,
        use_rth: bool,
    ) -> Result<Vec<HistogramData>> {
        let (n, unit) = period.parts()?;
        let unit = match unit {
            'D' => "days",
            'W' => "weeks",
            'M' => "months",
            'Y' => "years",
            _ => {
                return Err(Error::Invalid(format!(
                    "the histogram request got the period {period:?}, but a histogram covers days, weeks, months or years; give for example 3 days"
                )));
            }
        };
        let period = format!("{n} {unit}");
        let contract = contract.clone();
        let route = Route::open(
            self.ib,
            move |c, id| c.req_histogram_data(id, &contract, use_rth, &period),
            Some(Box::new(|c, id| c.cancel_histogram_data(id))),
        )?;
        route
            .answer("the histogram", |m| match m {
                Incoming::HistogramData { items, .. } => Some(items),
                _ => None,
            })
            .await
    }
}

/// See [`History::bars`]; await it for the bars.
#[must_use = "await the request"]
#[derive(Clone, Debug)]
pub struct BarsRequest {
    ib: IB,
    contract: Contract,
    period: Period,
    bar_size: BarSize,
    what_to_show: WhatToShow,
    end: Option<DateTime<Utc>>,
    use_rth: bool,
    options: Vec<TagValue>,
}

impl BarsRequest {
    /// Default [`WhatToShow::Trades`].
    pub fn what_to_show(mut self, what_to_show: WhatToShow) -> Self {
        self.what_to_show = what_to_show;
        self
    }

    /// The end of the last bar; `None` (the default) is now.
    pub fn end(mut self, end: Option<DateTime<Utc>>) -> Self {
        self.end = end;
        self
    }

    /// Only data from regular trading hours (default false: all hours).
    pub fn use_rth(mut self, use_rth: bool) -> Self {
        self.use_rth = use_rth;
        self
    }

    /// TWS's `chartOptions` (IB: "for internal use").
    pub fn options(mut self, options: Vec<TagValue>) -> Self {
        self.options = options;
        self
    }

    async fn run(self) -> Result<Vec<Bar>> {
        let duration = format_period(self.period)?;
        let end = tws_end(self.end);
        let Self {
            contract,
            bar_size,
            what_to_show,
            use_rth,
            options,
            ..
        } = self;
        let route = Route::open(
            &self.ib,
            move |c, id| {
                c.req_historical_data(
                    id,
                    &contract,
                    &end,
                    &duration,
                    bar_size.as_tws(),
                    what_to_show.as_tws(),
                    use_rth,
                    2,
                    false,
                    &options,
                )
            },
            Some(Box::new(|c, id| c.cancel_historical_data(id))),
        )?;
        let mut bars = Vec::new();
        route
            .answer("the historical bars", |m| match m {
                // Below server version 196 the bars message carries the end.
                Incoming::HistoricalData { bars: b, end, .. } => {
                    bars.extend(b);
                    end.is_some().then(|| std::mem::take(&mut bars))
                }
                Incoming::HistoricalDataEnd { .. } => Some(std::mem::take(&mut bars)),
                _ => None,
            })
            .await?
            .into_iter()
            .map(Bar::of)
            .collect()
    }
}

into_future!(BarsRequest => Vec<Bar>);

fn format_period(period: Period) -> Result<String> {
    let (n, unit) = period.parts()?;
    Ok(format!("{n} {unit}"))
}

/// Options of [`History::stream`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BarStreamOptions {
    /// Default [`WhatToShow::Trades`].
    pub what_to_show: WhatToShow,
    /// Only data from regular trading hours (default false: all hours).
    pub use_rth: bool,
    /// TWS's `chartOptions` (IB: "for internal use").
    pub options: Vec<TagValue>,
}

/// Bars as they come: five-second bars from [`crate::Market::bars`], or
/// historical bars and their updates from [`History::stream`]. Dropping the
/// stream cancels the subscription.
#[derive(Debug)]
pub struct BarStream {
    route: Route,
    queue: VecDeque<Bar>,
    last: Option<Bar>,
}

impl BarStream {
    pub(crate) fn new(route: Route) -> BarStream {
        BarStream {
            route,
            queue: VecDeque::new(),
            last: None,
        }
    }

    /// The next bar. `None` after [`BarStream::close`]; an error when TWS
    /// refuses the subscription or the connection closes. The stream ends
    /// after an error.
    pub async fn next(&mut self) -> Option<Result<Bar>> {
        loop {
            if let Some(bar) = self.queue.pop_front() {
                return Some(Ok(bar));
            }
            let bars = match self.route.next("the bar stream").await? {
                Ok(Incoming::RealtimeBar { bar, .. }) => Bar::real_time(bar).map(|b| vec![b]),
                // After a resubscription (error 10225) TWS sends the bars
                // again; keep the new ones only.
                Ok(Incoming::HistoricalData { bars, .. }) => bars
                    .into_iter()
                    .map(Bar::of)
                    .filter(|b| match (b, &self.last) {
                        (Ok(b), Some(last)) => b.time > last.time,
                        _ => true,
                    })
                    .collect(),
                Ok(Incoming::HistoricalDataUpdate { bar, .. }) => Bar::of(bar).map(|bar| {
                    // TWS repeats the current bar; skip copies and older bars.
                    match &self.last {
                        Some(last) if last.time > bar.time || *last == bar => vec![],
                        _ => vec![bar],
                    }
                }),
                Ok(_) => continue,
                Err(e) => Err(e),
            };
            match bars {
                Ok(bars) => {
                    self.last = bars.last().cloned().or(self.last.take());
                    self.queue.extend(bars);
                }
                Err(e) => {
                    self.close();
                    return Some(Err(e));
                }
            }
        }
    }

    /// Cancel the subscription. Dropping the stream does the same.
    pub fn close(&mut self) {
        self.queue.clear();
        self.route.close();
    }
}

/// See [`History::schedule`]; await it for the [`Schedule`].
#[must_use = "await the request"]
#[derive(Clone, Debug)]
pub struct ScheduleRequest {
    ib: IB,
    contract: Contract,
    period: Period,
    end: Option<DateTime<Utc>>,
    use_rth: bool,
}

impl ScheduleRequest {
    /// The end of the last session; `None` (the default) is now.
    pub fn end(mut self, end: Option<DateTime<Utc>>) -> Self {
        self.end = end;
        self
    }

    /// Only regular trading hours (default false: all sessions).
    pub fn use_rth(mut self, use_rth: bool) -> Self {
        self.use_rth = use_rth;
        self
    }

    async fn run(self) -> Result<Schedule> {
        let duration = format_period(self.period)?;
        let end = tws_end(self.end);
        let Self {
            contract, use_rth, ..
        } = self;
        let route = Route::open(
            &self.ib,
            move |c, id| {
                c.req_historical_data(
                    id,
                    &contract,
                    &end,
                    &duration,
                    "1 day",
                    "SCHEDULE",
                    use_rth,
                    2,
                    false,
                    &[],
                )
            },
            Some(Box::new(|c, id| c.cancel_historical_data(id))),
        )?;
        let (time_zone, sessions) = route
            .answer("the trading schedule", |m| match m {
                Incoming::HistoricalSchedule {
                    time_zone,
                    sessions,
                    ..
                } => Some((time_zone, sessions)),
                _ => None,
            })
            .await?;
        // TWS gives session times as yyyymmdd-hh:mm:ss in `time_zone`.
        let tz: chrono_tz::Tz = time_zone.parse().map_err(|_| {
            Error::Invalid(format!(
                "TWS sent the time zone {time_zone:?}, which is not in the IANA time zone database; report it to ibkit with your TWS version"
            ))
        })?;
        let at = |s: &str| {
            NaiveDateTime::parse_from_str(s, "%Y%m%d-%H:%M:%S")
                .ok()
                .and_then(|t| tz.from_local_datetime(&t).earliest())
                .map(|t| t.with_timezone(&Utc))
                .ok_or_else(|| bad_time(&s))
        };
        let sessions = sessions
            .iter()
            .map(|s| {
                Ok(Session {
                    date: NaiveDate::parse_from_str(&s.ref_date, "%Y%m%d")
                        .map_err(|_| bad_time(&s.ref_date))?,
                    start: at(&s.start_date_time)?,
                    end: at(&s.end_date_time)?,
                })
            })
            .collect::<Result<_>>()?;
        Ok(Schedule {
            time_zone,
            sessions,
        })
    }
}

into_future!(ScheduleRequest => Schedule);

/// See [`History::ticks`]; await it for the ticks, oldest first.
#[must_use = "await the request"]
#[derive(Clone, Debug)]
pub struct TicksRequest {
    ib: IB,
    contract: Contract,
    what_to_show: WhatToShow,
    start: Option<DateTime<Utc>>,
    end: Option<DateTime<Utc>>,
    count: u32,
    use_rth: bool,
    ignore_size: bool,
    options: Vec<TagValue>,
}

impl TicksRequest {
    /// The ticks from `start` on, instead of the ticks before the end.
    pub fn start(mut self, start: Option<DateTime<Utc>>) -> Self {
        self.start = start;
        self
    }

    /// The ticks before `end`; `None` (the default) is now.
    pub fn end(mut self, end: Option<DateTime<Utc>>) -> Self {
        self.end = end;
        self
    }

    /// How many ticks, 1 to 1000 (default 1000). TWS can send more when
    /// several ticks have the same second.
    pub fn count(mut self, count: u32) -> Self {
        self.count = count;
        self
    }

    /// Only ticks from regular trading hours (default false: all hours).
    pub fn use_rth(mut self, use_rth: bool) -> Self {
        self.use_rth = use_rth;
        self
    }

    /// Leave out bid/ask ticks that change only the size (default false).
    pub fn ignore_size(mut self, ignore_size: bool) -> Self {
        self.ignore_size = ignore_size;
        self
    }

    /// TWS's `miscOptions` (IB: "for internal use").
    pub fn options(mut self, options: Vec<TagValue>) -> Self {
        self.options = options;
        self
    }

    async fn run(self) -> Result<Vec<Tick>> {
        if !matches!(
            self.what_to_show,
            WhatToShow::Trades | WhatToShow::BidAsk | WhatToShow::Midpoint
        ) {
            return Err(Error::Invalid(format!(
                "the historical ticks request asked for {:?}, but historical ticks are Trades, BidAsk or Midpoint; give one of them, or request historical bars for other data",
                self.what_to_show
            )));
        }
        if self.start.is_some() && self.end.is_some() {
            return Err(Error::Invalid(
                "historical ticks take a start or an end time, not both; set one of them".into(),
            ));
        }
        if !(1..=1000).contains(&self.count) {
            return Err(Error::Invalid(format!(
                "historical ticks come 1 to 1000 at a time, not {}; set a count in that range and page with start or end",
                self.count
            )));
        }
        let start = tws_end(self.start);
        // With neither time set, the ticks before now.
        let end = tws_end(self.end.or(self.start.is_none().then(Utc::now)));
        let Self {
            contract,
            what_to_show,
            count,
            use_rth,
            ignore_size,
            options,
            ..
        } = self;
        let route = Route::open(
            &self.ib,
            move |c, id| {
                c.req_historical_ticks(
                    id,
                    &contract,
                    &start,
                    &end,
                    count as i32,
                    what_to_show.as_tws(),
                    use_rth,
                    ignore_size,
                    &options,
                )
            },
            Some(Box::new(|c, id| c.cancel_historical_ticks(id))),
        )?;
        let mut msgs = Vec::new();
        let msgs = route
            .answer("the historical ticks", |m| {
                let done = matches!(
                    m,
                    Incoming::HistoricalTicks { done: true, .. }
                        | Incoming::HistoricalTicksBidAsk { done: true, .. }
                        | Incoming::HistoricalTicksLast { done: true, .. }
                );
                msgs.push(m);
                done.then(|| std::mem::take(&mut msgs))
            })
            .await?;
        let mut ticks = Vec::new();
        for m in msgs {
            ticks.extend(historical_ticks(m)?);
        }
        Ok(ticks)
    }
}

/// The ticks of one historical ticks message (also the history that a
/// tick-by-tick request with a number of ticks sends first); none for
/// another message.
pub(crate) fn historical_ticks(m: Incoming) -> Result<Vec<Tick>> {
    match m {
        Incoming::HistoricalTicks { ticks, .. } => ticks
            .into_iter()
            .map(|t| {
                Ok(Tick::MidPoint {
                    time: tick_time(t.time)?,
                    price: t.price,
                })
            })
            .collect(),
        Incoming::HistoricalTicksBidAsk { ticks, .. } => ticks
            .into_iter()
            .map(|t| {
                Ok(Tick::BidAsk {
                    time: tick_time(t.time)?,
                    bid: t.price_bid,
                    ask: t.price_ask,
                    bid_size: t.size_bid,
                    ask_size: t.size_ask,
                    bid_past_low: t.tick_attrib_bid_ask.bid_past_low,
                    ask_past_high: t.tick_attrib_bid_ask.ask_past_high,
                })
            })
            .collect(),
        Incoming::HistoricalTicksLast { ticks, .. } => ticks
            .into_iter()
            .map(|t| {
                Ok(Tick::Last {
                    time: tick_time(t.time)?,
                    price: t.price,
                    size: t.size,
                    exchange: t.exchange,
                    special_conditions: t.special_conditions,
                    past_limit: t.tick_attrib_last.past_limit,
                    unreported: t.tick_attrib_last.unreported,
                })
            })
            .collect(),
        _ => Ok(Vec::new()),
    }
}

into_future!(TicksRequest => Vec<Tick>);
