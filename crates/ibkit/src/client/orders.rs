//! The rest of [`Orders`]: other clients' orders, completed orders,
//! executions, option exercise and what-if previews.

use super::{Orders, Side, Trade, TradeStatus};
use crate::ib::{Error, Result};
use crate::objects::{self, Timestamp};
use crate::state::{Collected, ReqKey};
use chrono::{DateTime, Datelike, NaiveDate, Utc};
use ibkit_tws::Incoming;
use ibkit_tws::consts::{UNSET_DOUBLE, UNSET_INTEGER};
use ibkit_tws::types::{CommissionReport, Contract, Execution, Order, SoftDollarTier};
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;

/// An execution of an order, with its commission report.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Fill {
    pub contract: Contract,
    pub execution: Execution,
    /// Empty (no `exec_id`) until TWS sends the report, right after the
    /// execution.
    pub commission_report: CommissionReport,
    /// The P&L that the fill realized. `None` until the commission report
    /// arrives, and for a fill that opens a position (TWS sends no value).
    pub realized_pnl: Option<f64>,
    /// Seconds since the Unix epoch when ibkit received the execution.
    pub time: Timestamp,
}

impl From<&objects::Fill> for Fill {
    fn from(f: &objects::Fill) -> Fill {
        Fill {
            contract: f.contract.clone(),
            execution: f.execution.clone(),
            commission_report: f.commission_report.clone(),
            realized_pnl: f.realized_pnl,
            time: f.time,
        }
    }
}

/// An order that is done (filled, cancelled or inactive), from
/// [`Orders::completed`].
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompletedOrder {
    pub contract: Contract,
    pub order: Order,
    pub status: TradeStatus,
    /// When the order was done; `None` when TWS sends no time or one in a
    /// form ibkit does not know.
    pub completed_time: Option<DateTime<Utc>>,
    /// TWS's description of the end, for example `"Filled Size: 100"`.
    pub completed_status: String,
}

/// Which executions [`Orders::executions`] returns. Every `None` (the
/// default) matches all.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ExecutionFilter {
    pub client_id: Option<i32>,
    pub account: Option<String>,
    /// Only executions after this time.
    pub since: Option<DateTime<Utc>>,
    pub symbol: Option<String>,
    /// The security type as TWS writes it, for example `"STK"` or `"OPT"`.
    pub sec_type: Option<String>,
    pub exchange: Option<String>,
    pub side: Option<Side>,
    /// Only executions of the last this many days (server version 200 or
    /// newer).
    pub last_days: Option<i32>,
    /// Only executions on these days (server version 200 or newer).
    pub dates: Vec<NaiveDate>,
}

impl ExecutionFilter {
    fn to_tws(&self) -> ibkit_tws::types::ExecutionFilter {
        let text = |s: &Option<String>| s.clone().unwrap_or_default();
        ibkit_tws::types::ExecutionFilter {
            client_id: self.client_id.unwrap_or(0),
            acct_code: text(&self.account),
            // TWS reads "yyyymmdd-hh:mm:ss" as UTC.
            time: self
                .since
                .map(|t| t.format("%Y%m%d-%H:%M:%S").to_string())
                .unwrap_or_default(),
            symbol: text(&self.symbol),
            sec_type: text(&self.sec_type),
            exchange: text(&self.exchange),
            side: self.side.map(String::from).unwrap_or_default(),
            last_n_days: self.last_days.unwrap_or(UNSET_INTEGER),
            specific_dates: self
                .dates
                .iter()
                .map(|d| d.year() * 10_000 + d.month() as i32 * 100 + d.day() as i32)
                .collect(),
        }
    }
}

/// The fields of a cancel that TWS takes for manual orders and CME tagging
/// rules (TWS's `OrderCancel`); see [`Trade::cancel_with`] and
/// [`Orders::cancel_all_with`]. Every `None` (the default) is not sent.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CancelOptions {
    /// When a broker or advisor entered the cancel by hand (sent as UTC
    /// `YYYYMMDD-HH:mm:ss`, as IB asks).
    pub manual_time: Option<DateTime<Utc>>,
    /// The operator of the order, for CME tagging.
    pub ext_operator: Option<String>,
    /// CME Rule 576's manual order indicator: the cancel is manual (true,
    /// sent as 1) or automated (false, 0).
    pub manual: Option<bool>,
}

impl CancelOptions {
    pub(super) fn to_tws(&self) -> ibkit_tws::types::OrderCancel {
        ibkit_tws::types::OrderCancel {
            // TWS reads "yyyymmdd-hh:mm:ss" as UTC.
            manual_order_cancel_time: self
                .manual_time
                .map(|t| t.format("%Y%m%d-%H:%M:%S").to_string())
                .unwrap_or_default(),
            ext_operator: self.ext_operator.clone().unwrap_or_default(),
            manual_order_indicator: self.manual.map_or(UNSET_INTEGER, i32::from),
        }
    }
}

/// How [`Orders::exercise`] sends the exercise.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ExerciseOptions {
    /// The account of the position (`None`: the only account, or TWS's
    /// default).
    pub account: Option<String>,
    /// Exercise against IB's automatic exercise rules, for example an
    /// option that is out of the money.
    pub override_rules: bool,
    /// When a broker or advisor entered the exercise by hand (sent as UTC
    /// `YYYYMMDD-HH:mm:ss`, as IB asks; server version 180 or newer).
    pub manual_time: Option<DateTime<Utc>>,
    /// The customer account of an introducing broker (server version 183
    /// or newer).
    pub customer_account: Option<String>,
    /// The customer is a professional (server version 184 or newer).
    pub professional_customer: bool,
}

/// What to do with an option position, for [`Orders::exercise`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ExerciseAction {
    Exercise,
    /// Let the option expire unexercised.
    Lapse,
}

impl ExerciseAction {
    fn as_tws(self) -> i32 {
        match self {
            Self::Exercise => 1,
            Self::Lapse => 2,
        }
    }
}

/// One margin figure of an [`OrderPreview`]: the account value now, the
/// change that the order makes and the value after it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MarginImpact {
    pub before: Option<f64>,
    pub change: Option<f64>,
    pub after: Option<f64>,
}

/// The margin and commission of an order that was not placed; see
/// [`Orders::preview`]. A value that TWS did not send is `None`.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OrderPreview {
    pub init_margin: MarginImpact,
    pub maint_margin: MarginImpact,
    pub equity_with_loan: MarginImpact,
    pub margin_currency: Option<String>,
    pub commission: Option<f64>,
    pub min_commission: Option<f64>,
    pub max_commission: Option<f64>,
    pub commission_currency: Option<String>,
    /// A warning TWS would show for the order, for example about its size.
    pub warning: Option<String>,
}

/// A time of a completed order, such as `"20260102 10:00:00 America/New_York"`
/// or the UTC form `"20260102-15:00:00"`.
fn parse_tws_time(s: &str) -> Option<DateTime<Utc>> {
    if let Ok(t) = chrono::NaiveDateTime::parse_from_str(s, "%Y%m%d-%H:%M:%S") {
        return Some(t.and_utc());
    }
    let (date, zone) = s.trim().rsplit_once(' ')?;
    let local = chrono::NaiveDateTime::parse_from_str(date, "%Y%m%d %H:%M:%S").ok()?;
    let zone: chrono_tz::Tz = zone.parse().ok()?;
    Some(
        local
            .and_local_timezone(zone)
            .earliest()?
            .with_timezone(&Utc),
    )
}

/// TWS bound an order to an API order id; see [`Orders::bound`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrderBound {
    pub perm_id: i64,
    pub client_id: i32,
    pub order_id: i32,
}

/// See [`Orders::bound`].
#[derive(Debug)]
pub struct OrderBoundStream {
    messages: mpsc::UnboundedReceiver<Incoming>,
    open: bool,
}

impl OrderBoundStream {
    /// The next binding. `None` after [`OrderBoundStream::close`]; an
    /// error when the connection closes, which ends the stream.
    pub async fn next(&mut self) -> Option<Result<OrderBound>> {
        while self.open {
            match self.messages.recv().await {
                Some(Incoming::OrderBound {
                    perm_id,
                    client_id,
                    order_id,
                }) => {
                    return Some(Ok(OrderBound {
                        perm_id,
                        client_id,
                        order_id,
                    }));
                }
                Some(_) => {}
                None => {
                    self.close();
                    return Some(Err(Error::Disconnected("the order binding stream")));
                }
            }
        }
        None
    }

    /// Stop the stream. TWS has no subscription to cancel.
    pub fn close(&mut self) {
        self.open = false;
        self.messages.close();
    }
}

impl Orders<'_> {
    /// Each order that TWS binds to an API order id from now on (TWS's
    /// `orderBound`): an order placed in TWS that a client id 0
    /// connection binds (see [`Orders::bind_manual_orders`]) gets the
    /// `order_id` and `client_id` that [`Orders::open`] and its
    /// [`Trade`] then show. The binding can arrive before TWS sends the
    /// order, so it is a stream of the connection and not an update of a
    /// trade.
    pub fn bound(&self) -> OrderBoundStream {
        OrderBoundStream {
            messages: self.ib.tap(|m| matches!(m, Incoming::OrderBound { .. })),
            open: true,
        }
    }

    /// The open orders of every client of this TWS and of TWS itself. The
    /// trades of other clients are for reading: their
    /// [`Trade::modify`] and [`Trade::cancel`] fail, because only the
    /// client that placed an order can change it.
    pub async fn all_open(&self) -> Result<Vec<Trade>> {
        Ok(self
            .ib
            .req_all_open_orders()
            .await?
            .into_iter()
            .map(|handle| Trade {
                ib: self.ib.clone(),
                handle,
            })
            .collect())
    }

    /// Bind orders that are placed in TWS from now on to this client, so
    /// that they show in [`Orders::open`] (`bind = false` stops it). Only
    /// client id 0 can do this; a client id 0 connection binds them at
    /// connect.
    pub fn bind_manual_orders(&self, bind: bool) -> Result<()> {
        let client_id = self.ib.client().client_id();
        if client_id != 0 {
            return Err(Error::Invalid(format!(
                "binding manual orders asked from client id {client_id}, but TWS binds manual orders only to client id 0; connect with client id 0 to bind them"
            )));
        }
        self.ib.req_auto_open_orders(bind)
    }

    /// The orders that are done, as TWS keeps them (orders of the current
    /// session and older ones TWS still shows). `api_only` leaves out the
    /// orders placed in TWS.
    pub async fn completed(&self, api_only: bool) -> Result<Vec<CompletedOrder>> {
        let items = self
            .ib
            .request("reqCompletedOrders", ReqKey::CompletedOrders, None, |c| {
                c.req_completed_orders(api_only)
            })
            .await?;
        Ok(items
            .into_iter()
            .filter_map(|item| match item {
                Collected::Msg(Incoming::CompletedOrder {
                    contract,
                    order,
                    state,
                }) => Some(CompletedOrder {
                    contract: *contract,
                    order: *order,
                    status: TradeStatus::from_tws(&state.status),
                    completed_time: parse_tws_time(&state.completed_time),
                    completed_status: state.completed_status,
                }),
                _ => None,
            })
            .collect())
    }

    /// The executions of today (and of the last days, with
    /// [`ExecutionFilter::last_days`]) that match `filter`, with their
    /// commission reports.
    pub async fn executions(&self, filter: &ExecutionFilter) -> Result<Vec<Fill>> {
        let fills = self.ib.req_executions(&filter.to_tws()).await?;
        // The commission reports arrive after the executions; read them from
        // the fills that the engine completed.
        let known: std::collections::HashMap<String, objects::Fill> = self
            .ib
            .fills()
            .into_iter()
            .map(|f| (f.execution.exec_id.clone(), f))
            .collect();
        Ok(fills
            .iter()
            .map(|f| Fill::from(known.get(&f.execution.exec_id).unwrap_or(f)))
            .collect())
    }

    /// Exercise `quantity` options of `contract`, or let them lapse. TWS
    /// reports the result as an order of this client.
    pub fn exercise(
        &self,
        contract: &Contract,
        action: ExerciseAction,
        quantity: i32,
        options: &ExerciseOptions,
    ) -> Result<()> {
        if quantity <= 0 {
            return Err(Error::Invalid(format!(
                "the exercise quantity is {quantity}; give the number of contracts to exercise or lapse, 1 or more"
            )));
        }
        let text = |s: &Option<String>| s.clone().unwrap_or_default();
        let c = self.ib.client();
        Ok(c.exercise_options(
            c.next_req_id(),
            contract,
            action.as_tws(),
            quantity,
            &text(&options.account),
            i32::from(options.override_rules),
            &options
                .manual_time
                .map(|t| t.format("%Y%m%d-%H:%M:%S").to_string())
                .unwrap_or_default(),
            &text(&options.customer_account),
            options.professional_customer,
        )?)
    }

    /// Cancel every open order of every client and of TWS, with the fields
    /// of `options`. [`Orders::cancel_all`] is the same with none.
    pub fn cancel_all_with(&self, options: &CancelOptions) -> Result<()> {
        Ok(self.ib.client().req_global_cancel(&options.to_tws())?)
    }

    /// The soft dollar tiers of the account, for
    /// [`Order::soft_dollar_tier`].
    pub async fn soft_dollar_tiers(&self) -> Result<Vec<SoftDollarTier>> {
        self.ib.req_soft_dollar_tiers().await
    }

    /// The margin and commission that `order` would have, without placing
    /// it (TWS's what-if order).
    pub async fn preview(&self, contract: &Contract, order: &Order) -> Result<OrderPreview> {
        let s = self.ib.what_if_order(contract, order).await?;
        let number = |v: &str| v.parse().ok().filter(|v: &f64| *v != UNSET_DOUBLE);
        let set = |v: f64| (v.is_finite() && v != UNSET_DOUBLE).then_some(v);
        let text = |v: String| (!v.is_empty()).then_some(v);
        let impact = |before: &str, change: &str, after: &str| MarginImpact {
            before: number(before),
            change: number(change),
            after: number(after),
        };
        Ok(OrderPreview {
            init_margin: impact(
                &s.init_margin_before,
                &s.init_margin_change,
                &s.init_margin_after,
            ),
            maint_margin: impact(
                &s.maint_margin_before,
                &s.maint_margin_change,
                &s.maint_margin_after,
            ),
            equity_with_loan: impact(
                &s.equity_with_loan_before,
                &s.equity_with_loan_change,
                &s.equity_with_loan_after,
            ),
            margin_currency: text(s.margin_currency),
            commission: set(s.commission),
            min_commission: set(s.min_commission),
            max_commission: set(s.max_commission),
            commission_currency: text(s.commission_currency),
            warning: text(s.warning_text),
        })
    }
}
