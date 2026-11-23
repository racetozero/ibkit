//! Market scanners; see [`Client::scanner`].

use super::Client;
use crate::ib::{Error, IB, Result};
use crate::state::{Event, RequestError, ScanHandle};
use ibkit_tws::types::{ContractDetails, ScanData, TagValue};
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;

impl Client {
    /// Market scanners: the contracts that rank highest by a scan code
    /// (top gainers, most active, ...), once or as they change.
    pub fn scanner(&self) -> Scanner<'_> {
        Scanner { ib: &self.ib }
    }
}

/// What to scan. `instrument`, `location` and `scan_code` take the codes
/// that [`Scanner::parameters`] lists. An unset filter does not filter.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ScannerSubscription {
    /// The instrument type, such as `STK`.
    pub instrument: String,
    /// The market, such as `STK.US.MAJOR`.
    pub location: String,
    /// The ranking, such as `TOP_PERC_GAIN` or `MOST_ACTIVE`.
    pub scan_code: String,
    /// The number of results; TWS sends at most 50.
    pub rows: Option<i32>,
    pub price_above: Option<f64>,
    pub price_below: Option<f64>,
    pub volume_above: Option<i32>,
    pub market_cap_above: Option<f64>,
    pub market_cap_below: Option<f64>,
    pub average_option_volume_above: Option<i32>,
    /// Bond ratings, such as `AAA`.
    pub moody_rating_above: Option<String>,
    pub moody_rating_below: Option<String>,
    pub sp_rating_above: Option<String>,
    pub sp_rating_below: Option<String>,
    /// Bond maturity dates as TWS takes them (`yyyymmdd`).
    pub maturity_date_above: Option<String>,
    pub maturity_date_below: Option<String>,
    pub coupon_rate_above: Option<f64>,
    pub coupon_rate_below: Option<f64>,
    /// Leave out convertible bonds.
    pub exclude_convertible: bool,
    /// TWS's scanner setting pairs, such as `Annual,true`.
    pub scanner_setting_pairs: Option<String>,
    /// `ALL`, `STOCK` or `ETF`.
    pub stock_type_filter: Option<String>,
    /// More filters by the filter codes that [`Scanner::parameters`]
    /// lists, such as `changePercAbove` = `5`.
    pub filters: Vec<TagValue>,
    /// TWS's `scannerSubscriptionOptions` (IB: "for internal use").
    pub options: Vec<TagValue>,
}

impl ScannerSubscription {
    fn to_tws(&self) -> ibkit_tws::types::ScannerSubscription {
        let unset = ibkit_tws::types::ScannerSubscription::default();
        let text = |s: &Option<String>| s.clone().unwrap_or_default();
        ibkit_tws::types::ScannerSubscription {
            number_of_rows: self.rows.unwrap_or(unset.number_of_rows),
            instrument: self.instrument.clone(),
            location_code: self.location.clone(),
            scan_code: self.scan_code.clone(),
            above_price: self.price_above.unwrap_or(unset.above_price),
            below_price: self.price_below.unwrap_or(unset.below_price),
            above_volume: self.volume_above.unwrap_or(unset.above_volume),
            market_cap_above: self.market_cap_above.unwrap_or(unset.market_cap_above),
            market_cap_below: self.market_cap_below.unwrap_or(unset.market_cap_below),
            average_option_volume_above: self
                .average_option_volume_above
                .unwrap_or(unset.average_option_volume_above),
            moody_rating_above: text(&self.moody_rating_above),
            moody_rating_below: text(&self.moody_rating_below),
            sp_rating_above: text(&self.sp_rating_above),
            sp_rating_below: text(&self.sp_rating_below),
            maturity_date_above: text(&self.maturity_date_above),
            maturity_date_below: text(&self.maturity_date_below),
            coupon_rate_above: self.coupon_rate_above.unwrap_or(unset.coupon_rate_above),
            coupon_rate_below: self.coupon_rate_below.unwrap_or(unset.coupon_rate_below),
            exclude_convertible: self.exclude_convertible,
            scanner_setting_pairs: text(&self.scanner_setting_pairs),
            stock_type_filter: text(&self.stock_type_filter),
        }
    }
}

/// One row of a scan result.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanResult {
    /// The position in the result set, from 0.
    pub rank: i32,
    /// The contract, with the market name. The scanner sends no other
    /// details; get them with `contracts().details`.
    pub contract_details: ContractDetails,
    pub distance: Option<String>,
    pub benchmark: Option<String>,
    pub projection: Option<String>,
    /// The legs of a combo, as TWS describes them.
    pub legs: Option<String>,
}

fn results(rows: Vec<ScanData>) -> Vec<ScanResult> {
    let text = |s: String| (!s.is_empty()).then_some(s);
    rows.into_iter()
        .map(|r| ScanResult {
            rank: r.rank,
            contract_details: r.contract_details,
            distance: text(r.distance),
            benchmark: text(r.benchmark),
            projection: text(r.projection),
            legs: text(r.legs_str),
        })
        .collect()
}

/// Market scanners; see [`Client::scanner`].
#[derive(Clone, Copy, Debug)]
pub struct Scanner<'a> {
    ib: &'a IB,
}

impl Scanner<'_> {
    /// The XML document of every instrument, location, scan code and
    /// filter that TWS knows. It is large (megabytes); look up the codes
    /// you need in it.
    pub async fn parameters(&self) -> Result<String> {
        self.ib.req_scanner_parameters().await
    }

    /// The current result set of `subscription`. The subscription is
    /// cancelled after the first result set.
    pub async fn scan(&self, subscription: &ScannerSubscription) -> Result<Vec<ScanResult>> {
        let rows = self
            .ib
            .req_scanner_data(
                &subscription.to_tws(),
                &subscription.options,
                &subscription.filters,
            )
            .await?;
        Ok(results(rows))
    }

    /// Stream the result sets of `subscription`: [`ScanStream::next`]
    /// gives each new result set. Dropping the stream cancels the
    /// subscription.
    pub fn stream(&self, subscription: &ScannerSubscription) -> Result<ScanStream> {
        // Subscribe to events before the request, so no result set is missed.
        let events = self.ib.events();
        let handle = self.ib.req_scanner_subscription(
            &subscription.to_tws(),
            &subscription.options,
            &subscription.filters,
        )?;
        let req_id = handle.read().req_id;
        Ok(ScanStream {
            ib: self.ib.clone(),
            req_id,
            handle,
            events,
            open: true,
        })
    }
}

/// The result sets of a scanner subscription; see [`Scanner::stream`].
///
/// A reader that falls behind gets the latest result set, not every
/// intermediate one.
#[derive(Debug)]
pub struct ScanStream {
    ib: IB,
    req_id: i32,
    handle: ScanHandle,
    events: broadcast::Receiver<Event>,
    open: bool,
}

impl ScanStream {
    /// The next result set. `None` after [`ScanStream::close`]; an error
    /// when TWS refuses the subscription or the connection closes. The
    /// stream ends after an error.
    pub async fn next(&mut self) -> Option<Result<Vec<ScanResult>>> {
        while self.open {
            match self.events.recv().await {
                Ok(Event::ScannerData(req_id)) if req_id == self.req_id => {
                    return Some(Ok(results(self.handle.read().rows.clone())));
                }
                Ok(Event::Error {
                    req_id,
                    code,
                    message,
                    ..
                }) if req_id == self.req_id && super::ends_request(code) => {
                    self.close();
                    return Some(Err(Error::Request(RequestError {
                        req_id,
                        code,
                        message,
                    })));
                }
                Ok(Event::Disconnected(_)) | Err(broadcast::error::RecvError::Closed) => {
                    self.open = false;
                    return Some(Err(Error::Disconnected("the scanner stream")));
                }
                Err(broadcast::error::RecvError::Lagged(_)) => {
                    return Some(Ok(results(self.handle.read().rows.clone())));
                }
                Ok(_) => {}
            }
        }
        None
    }

    /// Cancel the subscription. Dropping the stream does the same.
    pub fn close(&mut self) {
        if std::mem::take(&mut self.open)
            && self.ib.is_connected()
            && let Err(e) = self.ib.cancel_scanner_subscription(&self.handle)
        {
            tracing::warn!(error = %e, "cancelling the scanner stream failed");
        }
    }
}

impl Drop for ScanStream {
    fn drop(&mut self) {
        self.close();
    }
}
