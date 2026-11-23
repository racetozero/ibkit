//! [`Quote`]: what a market data request (`reqMktData`) delivers, typed.

use super::MarketData;
use super::market::Greeks;
use crate::objects::Timestamp;
use crate::state::TickerHandle;
use crate::ticker::RawTick;
use chrono::{DateTime, NaiveDate, Utc};
use ibkit_tws::consts::UNSET_DOUBLE;
use ibkit_tws::decode::EfpData;
use ibkit_tws::tick_type as tt;
use ibkit_tws::types::Contract;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// A time that TWS sends as seconds or milliseconds since the Unix epoch.
/// IB's documents say "epoch time" without the unit for some ticks; a value
/// above 10^11 (the year 5138 in seconds) is read as milliseconds.
pub(crate) fn epoch_time(v: i64) -> Option<DateTime<Utc>> {
    if v.abs() > 100_000_000_000 {
        DateTime::from_timestamp_millis(v)
    } else {
        DateTime::from_timestamp(v, 0)
    }
}

/// Whether trading in the contract is halted (TWS's halted tick).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Halt {
    /// Not halted. TWS sends this only for a contract in a TWS watchlist.
    NotHalted,
    /// A regulatory halt, with or without a volatility halt.
    General,
    /// The exchange halted trading for volatility.
    Volatility,
}

/// An exchange for physical (EFP) computation of a single stock future or
/// index future.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Efp {
    /// The annualized basis in basis points: the financing rate that the
    /// futures price implies.
    pub basis_points: Option<f64>,
    /// `basis_points` as TWS shows it.
    pub formatted_basis_points: Option<String>,
    /// The futures price that the EFP implies.
    pub implied_future: Option<f64>,
    /// Days until the future's last trade date.
    pub hold_days: Option<i32>,
    /// The future's last trade date as TWS sends it (`yyyymmdd`).
    pub future_last_trade_date: Option<String>,
    /// The effect of the dividends on the basis.
    pub dividend_impact: Option<f64>,
    /// The dividends expected up to the future's last trade date.
    pub dividends_to_last_trade_date: Option<f64>,
}

impl Efp {
    fn of(e: &EfpData) -> Efp {
        let number = |v: f64| (v.is_finite() && v != UNSET_DOUBLE).then_some(v);
        let text = |v: &str| (!v.is_empty()).then(|| v.to_string());
        Efp {
            basis_points: number(e.basis_points),
            formatted_basis_points: text(&e.formatted_basis_points),
            implied_future: number(e.implied_future),
            hold_days: (e.hold_days != i32::MAX).then_some(e.hold_days),
            future_last_trade_date: text(&e.future_last_trade_date),
            dividend_impact: number(e.dividend_impact),
            dividends_to_last_trade_date: number(e.dividends_to_last_trade_date),
        }
    }
}

/// One trade of TWS's time and sales feed (RT volume and RT trade volume
/// ticks).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RtTrade {
    pub price: Option<f64>,
    pub size: Option<f64>,
    pub time: Option<DateTime<Utc>>,
    /// The volume of the day so far.
    pub total_volume: Option<f64>,
    /// The volume-weighted average price of the day so far.
    pub vwap: Option<f64>,
    /// One market maker filled the whole trade.
    pub single_market_maker: bool,
}

impl RtTrade {
    /// TWS's `price;size;ms since epoch;total volume;VWAP;single MM`.
    fn parse(s: &str) -> Option<RtTrade> {
        let parts: Vec<&str> = s.split(';').collect();
        if parts.len() < 6 {
            return None;
        }
        let number = |s: &str| s.parse::<f64>().ok().filter(|v| v.is_finite());
        Some(RtTrade {
            price: number(parts[0]),
            size: number(parts[1]),
            time: parts[2]
                .parse()
                .ok()
                .and_then(DateTime::from_timestamp_millis),
            total_volume: number(parts[3]),
            vwap: number(parts[4]),
            single_market_maker: parts[5] == "true",
        })
    }
}

/// The dividends of a stock, as IB computes them (IB dividends tick).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Dividends {
    /// The sum of the dividends of the past 12 months.
    pub past_12_months: Option<f64>,
    /// The sum of the dividends of the next 12 months.
    pub next_12_months: Option<f64>,
    pub next_date: Option<NaiveDate>,
    pub next_amount: Option<f64>,
}

impl Dividends {
    /// TWS's `past 12 months,next 12 months,next date (yyyymmdd),next amount`.
    fn parse(s: &str) -> Option<Dividends> {
        let p: Vec<&str> = s.split(',').collect();
        if p.len() != 4 {
            return None;
        }
        let number = |s: &str| s.parse::<f64>().ok().filter(|v| v.is_finite());
        Some(Dividends {
            past_12_months: number(p[0]),
            next_12_months: number(p[1]),
            next_date: NaiveDate::parse_from_str(p[2], "%Y%m%d").ok(),
            next_amount: number(p[3]),
        })
    }
}

/// Top-of-book market data of one contract. A value that TWS has not sent
/// is `None`. Delayed data (see [`MarketData`]) fills the same fields as
/// live data, and `data` says which one the quote has.
///
/// The fields after `bbo_exchange` need a [`GenericTick`](super::GenericTick)
/// (see [`QuoteOptions`](super::QuoteOptions)); each field says which. TWS
/// sends many of them only for some security types (for example the
/// 13-week high for stocks).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Quote {
    pub contract: Contract,
    /// Seconds since the Unix epoch of the last update.
    pub time: Option<Timestamp>,
    /// The market data type of the values, as TWS reports it.
    pub data: MarketData,
    pub bid: Option<f64>,
    pub bid_size: Option<f64>,
    pub ask: Option<f64>,
    pub ask_size: Option<f64>,
    pub last: Option<f64>,
    pub last_size: Option<f64>,
    pub volume: Option<f64>,
    pub open: Option<f64>,
    pub high: Option<f64>,
    pub low: Option<f64>,
    /// The previous session's close.
    pub close: Option<f64>,
    /// The exchanges with the bid, the ask and the last trade, as letters
    /// that [`Contracts::smart_components`](super::Contracts::smart_components)
    /// of `bbo_exchange` explains.
    pub bid_exchange: Option<String>,
    pub ask_exchange: Option<String>,
    pub last_exchange: Option<String>,
    /// The time of the last trade.
    pub last_time: Option<DateTime<Utc>>,
    /// The time of the last trade, with a regulatory snapshot.
    pub last_regulatory_time: Option<DateTime<Utc>>,
    /// `None` when TWS does not know (it sends -1, usually with frozen data).
    pub halted: Option<Halt>,
    /// The implied yields of a bond at the bid, the ask and the last price.
    pub bid_yield: Option<f64>,
    pub ask_yield: Option<f64>,
    pub last_yield: Option<f64>,
    /// The greeks of TWS's option model, for an option. These are the
    /// greeks to hedge and measure risk with; the bid, ask and last
    /// computations differ from them only in the volatility implied by that
    /// price, so only their implied volatility is kept.
    pub greeks: Option<Greeks>,
    pub bid_implied_vol: Option<f64>,
    pub ask_implied_vol: Option<f64>,
    pub last_implied_vol: Option<f64>,
    /// The greeks at a price that the user set in TWS.
    pub custom_greeks: Option<Greeks>,
    /// The exchange for physical computations, for a single stock future
    /// or an index future: at the bid, ask, last, open, high, low and
    /// close.
    pub bid_efp: Option<Efp>,
    pub ask_efp: Option<Efp>,
    pub last_efp: Option<Efp>,
    pub open_efp: Option<Efp>,
    pub high_efp: Option<Efp>,
    pub low_efp: Option<Efp>,
    pub close_efp: Option<Efp>,
    /// The smallest price change of the market data (it can differ from
    /// the order tick size of the contract details).
    pub min_tick: Option<f64>,
    /// The exchange code for [`Contracts::smart_components`](super::Contracts::smart_components).
    pub bbo_exchange: Option<String>,
    /// TWS's snapshot permissions bitmask for the contract.
    pub snapshot_permissions: Option<i32>,
    /// `OptionVolume`.
    pub call_volume: Option<f64>,
    pub put_volume: Option<f64>,
    /// `OptionOpenInterest` (also the open interest of HSI futures).
    pub call_open_interest: Option<f64>,
    pub put_open_interest: Option<f64>,
    /// `HistoricalVolatility`: the 30-day historical volatility.
    pub historical_vol: Option<f64>,
    /// `AverageOptionVolume`: the average volume of the options.
    pub average_option_volume: Option<f64>,
    /// `OptionImpliedVolatility`: the 30-day implied volatility of the
    /// options on the contract.
    pub implied_vol: Option<f64>,
    /// `IndexFuturePremium`: the points the index future is over the index.
    pub index_future_premium: Option<f64>,
    /// `MiscellaneousStats`: the lows and highs of 13, 26 and 52 weeks and
    /// the average daily volume of 90 days.
    pub low_13_week: Option<f64>,
    pub high_13_week: Option<f64>,
    pub low_26_week: Option<f64>,
    pub high_26_week: Option<f64>,
    pub low_52_week: Option<f64>,
    pub high_52_week: Option<f64>,
    pub average_volume: Option<f64>,
    /// `MarkPrice`: the theoretical value that TWS uses for P&L.
    pub mark_price: Option<f64>,
    /// `CreditmanMarkPrice` (IB: not currently available).
    pub creditman_mark_price: Option<f64>,
    /// `CreditmanSlowMarkPrice`: the mark price of TWS's portfolio window.
    pub creditman_slow_mark_price: Option<f64>,
    /// `AuctionValues`: the shares, the price and the imbalance of the
    /// next auction if it were held now, and the regulatory imbalance.
    pub auction_volume: Option<f64>,
    pub auction_price: Option<f64>,
    pub auction_imbalance: Option<f64>,
    pub regulatory_imbalance: Option<f64>,
    /// `RtVolume`: the last trade of time and sales, with odd lots and
    /// unreportable trades.
    pub rt_volume: Option<RtTrade>,
    /// `RtTradeVolume`: the last trade of time and sales, without
    /// unreportable trades.
    pub rt_trade_volume: Option<RtTrade>,
    /// `Shortable`: above 2.5 at least 1000 shares can be borrowed, above
    /// 1.5 shares can be located, 1.5 or less none.
    pub shortable: Option<f64>,
    /// `Shortable`: the shares that can be sold short.
    pub shortable_shares: Option<f64>,
    /// `FundamentalRatios`: IB's fundamental ratios (`PEEXCLXOR`, ...);
    /// ratios that IB does not have are left out.
    pub fundamental_ratios: Option<BTreeMap<String, f64>>,
    /// `TradeCount`: trades today.
    pub trade_count: Option<f64>,
    /// `TradeRate`: trades per minute.
    pub trade_rate: Option<f64>,
    /// `VolumeRate`: shares per minute.
    pub volume_rate: Option<f64>,
    /// `LastRthTrade`: the last price of regular trading hours.
    pub last_rth_trade: Option<f64>,
    /// `RtHistoricalVolatility`: the 30-day real-time historical volatility.
    pub rt_historical_vol: Option<f64>,
    /// `IbDividends`.
    pub dividends: Option<Dividends>,
    /// `BondFactorMultiplier`: the current principal of a bond over its
    /// original principal.
    pub bond_factor_multiplier: Option<f64>,
    /// `ShortTermVolume`: the volume of the last 3, 5 and 10 minutes.
    pub short_term_volume_3_min: Option<f64>,
    pub short_term_volume_5_min: Option<f64>,
    pub short_term_volume_10_min: Option<f64>,
    /// `FuturesOpenInterest`.
    pub futures_open_interest: Option<f64>,
    /// `EtfNavClose`: the ETF's net asset value at today's and the previous
    /// close.
    pub etf_nav_close: Option<f64>,
    pub etf_nav_prior_close: Option<f64>,
    /// `EtfNavBidAsk`.
    pub etf_nav_bid: Option<f64>,
    pub etf_nav_ask: Option<f64>,
    /// `EtfNavLast`.
    pub etf_nav_last: Option<f64>,
    /// `EtfFrozenNavLast`: the last net asset value, with frozen data.
    pub etf_frozen_nav_last: Option<f64>,
    /// `EtfNavHighLow`.
    pub etf_nav_high: Option<f64>,
    pub etf_nav_low: Option<f64>,
    /// `IpoPrices`: the midpoint of the IPO price range, and the final IPO
    /// price.
    pub estimated_ipo_midpoint: Option<f64>,
    pub final_ipo_last: Option<f64>,
    /// `OddLot`: the odd-lot quote (server version 225 or newer).
    pub odd_lot_bid: Option<f64>,
    pub odd_lot_ask: Option<f64>,
    pub odd_lot_bid_size: Option<f64>,
    pub odd_lot_ask_size: Option<f64>,
    pub odd_lot_bid_exchange: Option<String>,
    pub odd_lot_ask_exchange: Option<String>,
    /// Reuters mutual fund data, as TWS sends it.
    pub reuters_mutual_funds: Option<String>,
    /// Social market analytics data, as TWS sends it.
    pub social_market_analytics: Option<String>,
}

impl Quote {
    pub(crate) fn of(ticker: &TickerHandle) -> Quote {
        let t = ticker.read();
        // TWS sends -1 for "no price" and 0 for "no size" on some ticks.
        let price = |v: f64| (v.is_finite() && v != -1.0).then_some(v);
        let size = |v: f64| (v.is_finite() && v >= 0.0).then_some(v);
        let raw_number = |tick_type: i32| match t.raw.get(&tick_type) {
            Some(RawTick::Number(v)) if v.is_finite() && *v != UNSET_DOUBLE => Some(*v),
            _ => None,
        };
        let raw_str = |tick_type: i32| match t.raw.get(&tick_type) {
            Some(RawTick::Text(v)) if !v.is_empty() => Some(v.as_str()),
            _ => None,
        };
        let raw_price = |tick_type: i32| raw_number(tick_type).filter(|v| *v != -1.0);
        let raw_size = |tick_type: i32| raw_number(tick_type).filter(|v| *v >= 0.0);
        let raw_text = |tick_type: i32| raw_str(tick_type).map(str::to_string);
        let raw_time = |tick_type: i32| {
            raw_str(tick_type)
                .and_then(|v| v.parse::<i64>().ok())
                .filter(|v| *v > 0)
                .and_then(epoch_time)
        };
        let efp = |e: &Option<EfpData>| e.as_ref().map(Efp::of);
        Quote {
            contract: t.contract.clone(),
            time: t.time,
            data: MarketData::from_code(t.market_data_type),
            bid: price(t.bid),
            bid_size: size(t.bid_size),
            ask: price(t.ask),
            ask_size: size(t.ask_size),
            last: price(t.last),
            last_size: size(t.last_size),
            volume: size(t.volume),
            open: price(t.open),
            high: price(t.high),
            low: price(t.low),
            close: price(t.close),
            bid_exchange: raw_text(tt::BID_EXCH),
            ask_exchange: raw_text(tt::ASK_EXCH),
            last_exchange: raw_text(tt::LAST_EXCH),
            last_time: raw_time(tt::LAST_TIMESTAMP),
            last_regulatory_time: raw_time(tt::LAST_REG_TIME),
            halted: raw_number(tt::HALTED).and_then(|v| match v as i32 {
                0 => Some(Halt::NotHalted),
                1 => Some(Halt::General),
                2 => Some(Halt::Volatility),
                _ => None,
            }),
            bid_yield: raw_number(tt::BID_YIELD),
            ask_yield: raw_number(tt::ASK_YIELD),
            last_yield: raw_number(tt::LAST_YIELD),
            greeks: t.model_greeks.map(Greeks::from),
            bid_implied_vol: t.bid_greeks.and_then(|g| g.implied_vol),
            ask_implied_vol: t.ask_greeks.and_then(|g| g.implied_vol),
            last_implied_vol: t.last_greeks.and_then(|g| g.implied_vol),
            custom_greeks: t.cust_greeks.map(Greeks::from),
            bid_efp: efp(&t.bid_efp),
            ask_efp: efp(&t.ask_efp),
            last_efp: efp(&t.last_efp),
            open_efp: efp(&t.open_efp),
            high_efp: efp(&t.high_efp),
            low_efp: efp(&t.low_efp),
            close_efp: efp(&t.close_efp),
            min_tick: (t.min_tick.is_finite()).then_some(t.min_tick),
            bbo_exchange: (!t.bbo_exchange.is_empty()).then(|| t.bbo_exchange.clone()),
            // TWS sends the permissions with the min tick (tickReqParams).
            snapshot_permissions: t.min_tick.is_finite().then_some(t.snapshot_permissions),
            call_volume: size(t.call_volume),
            put_volume: size(t.put_volume),
            call_open_interest: size(t.call_open_interest),
            put_open_interest: size(t.put_open_interest),
            historical_vol: size(t.hist_volatility),
            average_option_volume: raw_size(tt::AVG_OPT_VOLUME),
            implied_vol: size(t.implied_volatility),
            index_future_premium: raw_number(tt::INDEX_FUTURE_PREMIUM),
            low_13_week: raw_price(tt::LOW_13_WEEK),
            high_13_week: raw_price(tt::HIGH_13_WEEK),
            low_26_week: raw_price(tt::LOW_26_WEEK),
            high_26_week: raw_price(tt::HIGH_26_WEEK),
            low_52_week: raw_price(tt::LOW_52_WEEK),
            high_52_week: raw_price(tt::HIGH_52_WEEK),
            average_volume: raw_size(tt::AVG_VOLUME),
            mark_price: price(t.mark_price),
            creditman_mark_price: raw_price(tt::CREDITMAN_MARK_PRICE),
            creditman_slow_mark_price: raw_price(tt::CREDITMAN_SLOW_MARK_PRICE),
            auction_volume: raw_size(tt::AUCTION_VOLUME),
            auction_price: raw_price(tt::AUCTION_PRICE),
            auction_imbalance: raw_number(tt::AUCTION_IMBALANCE),
            regulatory_imbalance: raw_number(tt::REGULATORY_IMBALANCE),
            rt_volume: raw_text(tt::RT_VOLUME).and_then(|s| RtTrade::parse(&s)),
            rt_trade_volume: raw_text(tt::RT_TRD_VOLUME).and_then(|s| RtTrade::parse(&s)),
            shortable: raw_number(tt::SHORTABLE),
            shortable_shares: size(t.shortable_shares),
            fundamental_ratios: t.fundamental_ratios.as_ref().map(|ratios| {
                ratios
                    .iter()
                    .filter(|(_, v)| v.is_finite())
                    .map(|(k, v)| (k.clone(), *v))
                    .collect()
            }),
            trade_count: size(t.trade_count),
            trade_rate: size(t.trade_rate),
            volume_rate: size(t.volume_rate),
            last_rth_trade: raw_price(tt::LAST_RTH_TRADE),
            rt_historical_vol: raw_number(tt::RT_HISTORICAL_VOL),
            dividends: raw_text(tt::IB_DIVIDENDS).and_then(|s| Dividends::parse(&s)),
            bond_factor_multiplier: raw_number(tt::BOND_FACTOR_MULTIPLIER),
            short_term_volume_3_min: raw_size(tt::SHORT_TERM_VOLUME_3_MIN),
            short_term_volume_5_min: raw_size(tt::SHORT_TERM_VOLUME_5_MIN),
            short_term_volume_10_min: raw_size(tt::SHORT_TERM_VOLUME_10_MIN),
            futures_open_interest: size(t.futures_open_interest),
            etf_nav_close: raw_price(tt::ETF_NAV_CLOSE),
            etf_nav_prior_close: raw_price(tt::ETF_NAV_PRIOR_CLOSE),
            etf_nav_bid: raw_price(tt::ETF_NAV_BID),
            etf_nav_ask: raw_price(tt::ETF_NAV_ASK),
            etf_nav_last: raw_price(tt::ETF_NAV_LAST),
            etf_frozen_nav_last: raw_price(tt::ETF_FROZEN_NAV_LAST),
            etf_nav_high: raw_price(tt::ETF_NAV_HIGH),
            etf_nav_low: raw_price(tt::ETF_NAV_LOW),
            estimated_ipo_midpoint: raw_price(tt::ESTIMATED_IPO_MIDPOINT),
            final_ipo_last: raw_price(tt::FINAL_IPO_LAST),
            odd_lot_bid: raw_price(tt::ODD_LOT_BID),
            odd_lot_ask: raw_price(tt::ODD_LOT_ASK),
            odd_lot_bid_size: raw_size(tt::ODD_LOT_BID_SIZE),
            odd_lot_ask_size: raw_size(tt::ODD_LOT_ASK_SIZE),
            odd_lot_bid_exchange: raw_text(tt::ODD_LOT_BID_EXCH),
            odd_lot_ask_exchange: raw_text(tt::ODD_LOT_ASK_EXCH),
            reuters_mutual_funds: raw_text(tt::REUTERS_2_MUTUAL_FUNDS),
            social_market_analytics: raw_text(tt::SOCIAL_MARKET_ANALYTICS),
        }
    }

    /// The midpoint of bid and ask, when both are there.
    pub fn mid(&self) -> Option<f64> {
        Some((self.bid? + self.ask?) / 2.0)
    }
}
