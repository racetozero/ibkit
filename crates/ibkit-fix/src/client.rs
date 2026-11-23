//! The FIX client: one logged-on FIX session with IB, in the shape of the
//! TWS API's `ibkit::Client`.
//!
//! - [`Client::orders`] places orders, combos, option exercises and what-if
//!   previews, and asks IB for the status of all open orders. Each placed
//!   order is a [`Trade`] that you can wait on, read updates from, modify,
//!   pause and cancel. Its state comes from IB's ExecutionReports.
//! - [`Client::allocations`] sends post-trade allocations and waits for
//!   IB's ack.
//! - [`Client::bulletins`] and [`Client::reports`] stream IB's bulletins and
//!   every ExecutionReport (also those of orders placed in TWS, by an
//!   earlier process, or on a drop-copy session).
//! - [`Client::send`] and [`Client::messages`] are the raw FIX messages, for
//!   anything else.
//!
//! ```no_run
//! use ibkit_fix::{Client, IbOrder, Side, TradeStatus};
//! use ibkit_tws::types::{Contract, Order};
//! # async fn demo() -> ibkit_fix::Result<()> {
//! let fix = Client::connect("127.0.0.1:4101")
//!     .sender_comp_id("myuser")
//!     .account("U1234567")
//!     .store("ibkit-fix.seq")
//!     .await?;
//! let aapl = Contract::stock("AAPL", "SMART", "USD");
//! let trade = fix.orders().place(&aapl, Order::midpoint_peg(Side::Buy, 100.0, 150.0))?;
//! assert_eq!(trade.done().await?, TradeStatus::Filled);
//! # Ok(()) }
//! ```

use crate::ib::{
    self, AllocStatus, AllocTransType, AllocationAck, Bulletin, ExecutionReport, ExerciseType,
    OrderCancelReject, WhatIf,
};
use crate::message::{Message, parse_utc_timestamp};
use crate::order::{Extras, Leg};
use crate::session::{FileStore, SeqStore, SessionConfig, SessionEvent};
use crate::tags::{self, msg_type};
use crate::transport::{self, FixEvent, FixHandle, rustls};
use chrono::{DateTime, Utc};
use ibkit_tws::types::{Contract, Order};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::future::{Future, IntoFuture};
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;
use tokio::sync::{broadcast, mpsc, oneshot, watch};

/// What can go wrong in the [`Client`] API.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The request cannot be sent as it is; the text says what to change.
    #[error("{0}")]
    Invalid(String),
    #[error(
        "could not open a connection to {address}: {source}; check the host and port, and that IB's FIX gateway (or your stunnel or VPN end point) listens there"
    )]
    Connect {
        address: String,
        #[source]
        source: std::io::Error,
    },
    #[error(
        "the FIX logon failed: {0}; check SenderCompID (your IB user name), TargetCompID (IB's default is \"IB\"), and that both sides expect the same sequence numbers (connect with the reset on logon option if IB agrees)"
    )]
    Logon(String),
    #[error("the FIX session closed before {0} completed")]
    Disconnected(&'static str),
    #[error(
        "the request came while the FIX session is not logged on (it is closed or reconnecting); wait until the client is connected again, then send the request again"
    )]
    NotConnected,
    #[error(
        "{what} got no answer from IB within {timeout:?}; set a longer request timeout when you connect, or ask IB FIX support whether the session is set up for it"
    )]
    Timeout {
        what: &'static str,
        timeout: Duration,
    },
    /// IB rejected the order (39=8); `code` is OrdRejReason (103).
    #[error("order {cl_ord_id} was rejected with reason {code}: {message}")]
    OrderRejected {
        cl_ord_id: String,
        code: i32,
        message: String,
    },
    /// IB refused a modify or cancel (35=9); `code` is CxlRejReason (102):
    /// 0 too late, 1 unknown order, 2 broker option, 3 already pending.
    #[error("IB refused to {request} order {cl_ord_id} with reason {code}: {message}")]
    CancelRejected {
        cl_ord_id: String,
        request: &'static str,
        code: i32,
        message: String,
    },
    /// IB rejected an allocation (87=1); `code` is AllocRejCode (88).
    #[error("allocation {alloc_id} was rejected with code {code}: {message}")]
    AllocationRejected {
        alloc_id: String,
        code: i32,
        message: String,
    },
}

pub type Result<T> = std::result::Result<T, Error>;

impl From<ib::MappingError> for Error {
    fn from(e: ib::MappingError) -> Self {
        Error::Invalid(e.0)
    }
}

/// Where an order is in its life; the same variants as `ibkit::TradeStatus`
/// of the TWS API.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TradeStatus {
    /// Sent, not yet acknowledged (and 39=A pending new).
    PendingSubmit,
    /// Acknowledged but not working: a child waiting for its parent, a
    /// short sale waiting for a locate, or done for the day.
    PreSubmitted,
    /// Working.
    Submitted,
    /// A cancel was sent and is not confirmed yet.
    PendingCancel,
    /// Fully filled. Done.
    Filled,
    /// Cancelled by you or by IB, expired, or rejected. Done.
    Cancelled,
    /// Not working and not coming back. Done.
    Inactive,
}

impl TradeStatus {
    pub fn is_done(self) -> bool {
        matches!(self, Self::Filled | Self::Cancelled | Self::Inactive)
    }

    /// The status that an ExecutionReport gives, or `None` when OrdStatus
    /// (39) is not one IB sends.
    fn of(er: &ExecutionReport) -> Option<Self> {
        Some(match er.ord_status.as_str() {
            "A" => Self::PendingSubmit,
            // IB acks a child order and a short sale without shares as New;
            // WorkingIndicator 636=N and 6236=SLAL say it is not working.
            "0" if er.working_indicator == "N" || er.short_sell_availability == "SLAL" => {
                Self::PreSubmitted
            }
            "0" | "1" | "5" | "7" | "B" | "D" | "E" => Self::Submitted,
            // Done for day and suspended orders can work again later.
            "3" | "9" => Self::PreSubmitted,
            "6" => Self::PendingCancel,
            "2" => Self::Filled,
            "4" | "8" | "C" => Self::Cancelled,
            _ => return None,
        })
    }
}

/// One execution of an order.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Fill {
    pub exec_id: String,
    /// TransactTime (60). When IB sends none or one that is not a FIX UTC
    /// timestamp, the time the report arrived; the raw text is
    /// `report.transact_time`.
    pub time: DateTime<Utc>,
    pub shares: f64,
    pub price: f64,
    /// Where it executed (30); the clearing house for exercises and assignments.
    pub market: String,
    /// LegRefID (654) of a combo leg fill; empty for the order itself.
    pub leg: String,
    /// The ExecutionReport, with IB's liquidation (6959), orphan trade
    /// (8093), liquidity (851) and venue execution id (6568) fields.
    pub report: ExecutionReport,
}

impl Fill {
    fn of(er: &ExecutionReport) -> Fill {
        let time = parse_utc_timestamp(&er.transact_time)
            .map(DateTime::<Utc>::from)
            .unwrap_or_else(|| {
                tracing::warn!(
                    transact_time = %er.transact_time,
                    exec_id = %er.exec_id,
                    "the fill has no valid TransactTime (60); it gets the time it arrived"
                );
                Utc::now()
            });
        Fill {
            exec_id: er.exec_id.clone(),
            time,
            shares: er.last_shares,
            price: er.last_px,
            market: er.last_mkt.clone(),
            leg: if er.multi_leg_reporting_type == "2" {
                er.leg_ref_id.clone()
            } else {
                String::new()
            },
            report: er.clone(),
        }
    }
}

/// A change to a [`Trade`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    tag = "type"
)]
pub enum TradeUpdate {
    Status {
        status: TradeStatus,
    },
    Fill {
        fill: Box<Fill>,
    },
    /// IB busted the fill `exec_id` (ExecTransType 1); it is gone from
    /// [`Trade::fills`].
    Busted {
        exec_id: String,
    },
    /// IB corrected the fill `exec_id` (ExecTransType 2) to `fill`.
    Corrected {
        exec_id: String,
        fill: Box<Fill>,
    },
}

struct TradeState {
    contract: Contract,
    order: Order,
    combo: bool,
    extras: Extras,
    /// The ClOrdID IB last accepted; a modify or cancel refers to it.
    current: String,
    chain: Vec<String>,
    order_id: String,
    status: TradeStatus,
    filled: f64,
    remaining: f64,
    avg_price: f64,
    fills: Vec<Fill>,
    reports: Vec<ExecutionReport>,
    log: Vec<TradeUpdate>,
    rejection: Option<(i32, String)>,
    /// The session ended for good; nothing more arrives.
    closed: bool,
}

impl TradeState {
    fn new(contract: &Contract, order: Order, combo: bool, extras: Extras, id: &str) -> Self {
        TradeState {
            contract: contract.clone(),
            remaining: order.total_quantity,
            order,
            combo,
            extras,
            current: id.into(),
            chain: vec![id.into()],
            order_id: String::new(),
            status: TradeStatus::PendingSubmit,
            filled: 0.0,
            avg_price: 0.0,
            fills: Vec::new(),
            reports: Vec::new(),
            log: Vec::new(),
            rejection: None,
            closed: false,
        }
    }

    /// An order that this client did not place, from IB's report on it.
    fn from_report(er: &ExecutionReport, account: &str) -> Self {
        let contract = Contract {
            symbol: er.symbol.clone(),
            sec_type: match er.security_type.as_str() {
                "" | "CS" => "STK",
                "MULTILEG" | "MLEG" => "BAG",
                other => other,
            }
            .into(),
            local_symbol: er.local_symbol.clone(),
            currency: er.currency.clone(),
            exchange: er.ex_destination.clone(),
            primary_exchange: er.security_exchange.clone(),
            last_trade_date_or_contract_month: format!(
                "{}{}",
                er.maturity_month_year, er.maturity_day
            ),
            right: match er.put_or_call.as_str() {
                "0" => "P",
                "1" => "C",
                _ => "",
            }
            .into(),
            strike: er.strike_price,
            ..Contract::default()
        };
        let order = Order {
            action: match er.side.as_str() {
                "1" => "BUY",
                "5" | "6" => "SSHORT",
                _ => "SELL",
            }
            .into(),
            total_quantity: er.order_qty,
            order_type: match er.ord_type.as_str() {
                "1" => "MKT",
                "2" => "LMT",
                "3" => "STP",
                "4" => "STP LMT",
                other => other,
            }
            .into(),
            lmt_price: er.price,
            aux_price: er.stop_px,
            account: if er.account.is_empty() {
                account.into()
            } else {
                er.account.clone()
            },
            ..Order::default()
        };
        let combo = contract.sec_type == "BAG";
        TradeState::new(&contract, order, combo, Extras::default(), &er.cl_ord_id)
    }

    fn set_status(&mut self, status: TradeStatus) {
        if self.status != status {
            self.status = status;
            self.log.push(TradeUpdate::Status { status });
        }
    }

    /// Apply one ExecutionReport. Fills are keyed by ExecID, so a report
    /// that arrives twice (a status replay, a resend) adds nothing.
    fn apply(&mut self, er: &ExecutionReport) {
        self.reports.push(er.clone());
        if !er.order_id.is_empty() && er.order_id != "0" {
            self.order_id = er.order_id.clone();
        }
        // IB sends ExecID 0 on reports that are not executions.
        let execution = !er.exec_id.is_empty() && er.exec_id != "0";
        match er.exec_trans_type.as_str() {
            "1" => {
                if let Some(i) = self.fills.iter().position(|f| f.exec_id == er.exec_ref_id) {
                    self.fills.remove(i);
                    self.log.push(TradeUpdate::Busted {
                        exec_id: er.exec_ref_id.clone(),
                    });
                }
            }
            "2" => {
                if let Some(f) = self.fills.iter_mut().find(|f| f.exec_id == er.exec_ref_id) {
                    *f = Fill::of(er);
                    self.log.push(TradeUpdate::Corrected {
                        exec_id: er.exec_ref_id.clone(),
                        fill: Box::new(f.clone()),
                    });
                }
            }
            "3" => {}
            _ if execution
                && er.last_shares > 0.0
                && !self.fills.iter().any(|f| f.exec_id == er.exec_id) =>
            {
                let fill = Fill::of(er);
                self.fills.push(fill.clone());
                self.log.push(TradeUpdate::Fill {
                    fill: Box::new(fill),
                });
            }
            _ => {}
        }
        // A leg report (442=2) carries the leg's quantities, not the combo's.
        if er.multi_leg_reporting_type == "2" {
            return;
        }
        self.filled = er.cum_qty;
        self.remaining = er.leaves_qty;
        self.avg_price = er.avg_px;
        if er.ord_status == "8" {
            self.rejection = Some((er.ord_rej_reason.parse().unwrap_or(0), er.text.clone()));
        }
        if let Some(status) = TradeStatus::of(er) {
            self.set_status(status);
        }
    }
}

struct TradeCell {
    state: Mutex<TradeState>,
    changed: watch::Sender<()>,
}

enum Request {
    Modify {
        trade: Arc<TradeCell>,
        order: Box<Order>,
        tx: oneshot::Sender<Result<()>>,
    },
    Cancel {
        trade: Arc<TradeCell>,
        tx: oneshot::Sender<Result<()>>,
    },
    Preview {
        tx: oneshot::Sender<Result<WhatIf>>,
    },
}

#[derive(Default)]
struct StatusQuery {
    found: Vec<Arc<TradeCell>>,
    waiters: Vec<oneshot::Sender<Result<Vec<Arc<TradeCell>>>>>,
}

#[derive(Default)]
struct Book {
    /// Every ClOrdID of every order chain.
    trades: HashMap<String, Arc<TradeCell>>,
    /// Modify, cancel and preview requests by their ClOrdID.
    requests: HashMap<String, Request>,
    refreshes: HashMap<String, Vec<oneshot::Sender<Result<TradeStatus>>>>,
    status: Option<StatusQuery>,
    allocations: HashMap<String, oneshot::Sender<Result<AllocationAck>>>,
}

struct Inner {
    account: String,
    sender_location_id: Option<String>,
    request_timeout: Option<Duration>,
    /// ClOrdIDs are `<prefix><n>`; the prefix is the connect time, so IDs
    /// do not repeat after a restart on a persisted session.
    id_prefix: String,
    next_id: AtomicU64,
    link: Mutex<Option<FixHandle>>,
    closing: AtomicBool,
    closed: watch::Sender<bool>,
    book: Mutex<Book>,
    bulletins: broadcast::Sender<Bulletin>,
    reports: broadcast::Sender<ExecutionReport>,
    acks: broadcast::Sender<AllocationAck>,
    messages: broadcast::Sender<Message>,
}

impl Inner {
    fn next_id(&self) -> String {
        format!(
            "{}{}",
            self.id_prefix,
            self.next_id.fetch_add(1, Ordering::Relaxed)
        )
    }

    fn send(&self, m: Message) -> Result<()> {
        match &*self.link.lock() {
            Some(h) => h.send(m).map_err(|_| Error::NotConnected),
            None => Err(Error::NotConnected),
        }
    }

    /// Wait for the answer to a request; on a timeout, `forget` removes the
    /// request from the book.
    async fn wait<T>(
        &self,
        what: &'static str,
        rx: oneshot::Receiver<Result<T>>,
        forget: impl FnOnce(&mut Book),
    ) -> Result<T> {
        let answer = match self.request_timeout {
            Some(timeout) => match tokio::time::timeout(timeout, rx).await {
                Ok(a) => a,
                Err(_) => {
                    forget(&mut self.book.lock());
                    return Err(Error::Timeout { what, timeout });
                }
            },
            None => rx.await,
        };
        answer.map_err(|_| Error::Disconnected(what))?
    }

    /// Fill in the defaults of the connection.
    fn prepare(&self, mut order: Order, mut extras: Extras) -> (Order, Extras) {
        if order.account.is_empty() {
            order.account = self.account.clone();
        }
        if extras.sender_location_id.is_none() {
            extras.sender_location_id = self.sender_location_id.clone();
        }
        (order, extras)
    }

    /// Register a new order under `id`, then send `m`.
    fn open_trade(self: &Arc<Self>, id: String, state: TradeState, m: Message) -> Result<Trade> {
        let cell = Arc::new(TradeCell {
            state: Mutex::new(state),
            changed: watch::channel(()).0,
        });
        self.book.lock().trades.insert(id.clone(), cell.clone());
        if let Err(e) = self.send(m) {
            self.book.lock().trades.remove(&id);
            return Err(e);
        }
        Ok(Trade {
            inner: self.clone(),
            cell,
        })
    }

    fn on_message(&self, m: Message) {
        let _ = self.messages.send(m.clone());
        match m.msg_type.as_str() {
            msg_type::EXECUTION_REPORT => {
                if let Some(er) = ExecutionReport::from_message(&m) {
                    // After the trade has it, so a reader of Client::reports
                    // sees the Trade in its new state.
                    self.on_report(er.clone());
                    let _ = self.reports.send(er);
                }
            }
            msg_type::ORDER_CANCEL_REJECT => {
                if let Some(r) = OrderCancelReject::from_message(&m) {
                    self.on_cancel_reject(r);
                }
            }
            msg_type::NEWS => {
                if let Some(b) = Bulletin::from_message(&m) {
                    let _ = self.bulletins.send(b);
                }
            }
            msg_type::ALLOCATION_ACK => {
                if let Some(ack) = AllocationAck::from_message(&m) {
                    let _ = self.acks.send(ack.clone());
                    if let Some(tx) = self.book.lock().allocations.remove(&ack.alloc_id) {
                        let _ = tx.send(match ack.status() {
                            AllocStatus::Rejected => Err(Error::AllocationRejected {
                                alloc_id: ack.alloc_id.clone(),
                                code: ack.reject_code.parse().unwrap_or(0),
                                message: ack.text.clone(),
                            }),
                            _ => Ok(ack),
                        });
                    }
                }
            }
            other => tracing::debug!(
                msg_type = other,
                "FIX message for the raw message feed only"
            ),
        }
    }

    fn on_report(&self, er: ExecutionReport) {
        let mut book = self.book.lock();
        if er.is_status_end() {
            if let Some(q) = book.status.take() {
                for w in q.waiters {
                    let _ = w.send(Ok(q.found.clone()));
                }
            }
            return;
        }
        if matches!(
            book.requests.get(&er.cl_ord_id),
            Some(Request::Preview { .. })
        ) {
            if let Some(Request::Preview { tx }) = book.requests.remove(&er.cl_ord_id) {
                let _ = tx.send(if er.ord_status == "8" {
                    Err(Error::OrderRejected {
                        cl_ord_id: er.cl_ord_id.clone(),
                        code: er.ord_rej_reason.parse().unwrap_or(0),
                        message: er.text.clone(),
                    })
                } else {
                    Ok(er.what_if.clone())
                });
            }
            return;
        }
        // An empty ClOrdID (a report without tag 11 or 41) names no order.
        let known = [&er.cl_ord_id, &er.orig_cl_ord_id]
            .into_iter()
            .filter(|id| !id.is_empty())
            .find_map(|id| book.trades.get(id))
            .cloned();
        let status_reply = er.exec_trans_type == "3" && book.status.is_some();
        let cell = match known {
            Some(cell) => cell,
            None if status_reply && !er.cl_ord_id.is_empty() => {
                let cell = Arc::new(TradeCell {
                    state: Mutex::new(TradeState::from_report(&er, &self.account)),
                    changed: watch::channel(()).0,
                });
                book.trades.insert(er.cl_ord_id.clone(), cell.clone());
                cell
            }
            // Not ours: Client::reports has it.
            None => return,
        };
        // A modify made in TWS arrives with a ClOrdID of its own and ours in
        // OrigClOrdID (150=5 or 150=D); later requests must refer to it.
        if !er.cl_ord_id.is_empty() && !book.trades.contains_key(&er.cl_ord_id) {
            book.trades.insert(er.cl_ord_id.clone(), cell.clone());
            let mut t = cell.state.lock();
            t.chain.push(er.cl_ord_id.clone());
            if matches!(er.exec_type.as_str(), "5" | "D") {
                t.current = er.cl_ord_id.clone();
            }
        }
        if status_reply
            && let Some(q) = &mut book.status
            && !q.found.iter().any(|c| Arc::ptr_eq(c, &cell))
        {
            q.found.push(cell.clone());
        }
        // A rejected modify leaves the order as it was.
        let modify_rejected = er.exec_type == "8"
            && matches!(
                book.requests.get(&er.cl_ord_id),
                Some(Request::Modify { .. })
            );
        let (status, done) = {
            let mut t = cell.state.lock();
            if !modify_rejected {
                t.apply(&er);
            }
            (t.status, t.status.is_done())
        };
        let pending = matches!(er.exec_type.as_str(), "A" | "E" | "6");
        match book.requests.remove(&er.cl_ord_id) {
            Some(Request::Modify { tx, .. }) if modify_rejected => {
                let _ = tx.send(Err(Error::OrderRejected {
                    cl_ord_id: er.cl_ord_id.clone(),
                    code: er.ord_rej_reason.parse().unwrap_or(0),
                    message: er.text.clone(),
                }));
            }
            // IB acks a modify with 150=5, or with 150=0 for a pause.
            Some(Request::Modify { trade, order, tx }) if !pending => {
                {
                    let mut t = trade.state.lock();
                    t.current = er.cl_ord_id.clone();
                    t.order = *order;
                }
                let _ = tx.send(Ok(()));
            }
            Some(Request::Cancel { tx, .. }) if status == TradeStatus::Cancelled => {
                let _ = tx.send(Ok(()));
            }
            Some(other) => {
                book.requests.insert(er.cl_ord_id.clone(), other);
            }
            None => {}
        }
        if done {
            // Requests that the end of the order answers.
            let ids: Vec<String> = book
                .requests
                .iter()
                .filter(|(_, r)| match r {
                    Request::Modify { trade, .. } | Request::Cancel { trade, .. } => {
                        Arc::ptr_eq(trade, &cell)
                    }
                    Request::Preview { .. } => false,
                })
                .map(|(id, _)| id.clone())
                .collect();
            for id in ids {
                let message = format!("the order was {status:?} first");
                match book.requests.remove(&id) {
                    Some(Request::Cancel { tx, .. }) => {
                        let _ = tx.send(if status == TradeStatus::Cancelled {
                            Ok(())
                        } else {
                            Err(Error::CancelRejected {
                                cl_ord_id: id,
                                request: "cancel",
                                code: 0,
                                message,
                            })
                        });
                    }
                    Some(Request::Modify { tx, .. }) => {
                        let _ = tx.send(Err(Error::CancelRejected {
                            cl_ord_id: id,
                            request: "modify",
                            code: 0,
                            message,
                        }));
                    }
                    _ => {}
                }
            }
        }
        if let Some(waiters) = book.refreshes.remove(&er.cl_ord_id) {
            for w in waiters {
                let _ = w.send(Ok(status));
            }
        }
        drop(book);
        cell.changed.send_replace(());
    }

    fn on_cancel_reject(&self, r: OrderCancelReject) {
        let request = self.book.lock().requests.remove(&r.cl_ord_id);
        let error = |request| Error::CancelRejected {
            cl_ord_id: r.cl_ord_id.clone(),
            request,
            code: r.cxl_rej_reason.parse().unwrap_or(0),
            message: r.text.clone(),
        };
        match request {
            Some(Request::Modify { tx, .. }) => {
                let _ = tx.send(Err(error("modify")));
            }
            Some(Request::Cancel { tx, .. }) => {
                let _ = tx.send(Err(error("cancel")));
            }
            Some(other) => {
                self.book.lock().requests.insert(r.cl_ord_id.clone(), other);
            }
            None => {
                tracing::info!(cl_ord_id = %r.cl_ord_id, text = %r.text, "OrderCancelReject for a request this client did not send")
            }
        }
    }

    fn close(&self) {
        self.closing.store(true, Ordering::Relaxed);
        if let Some(h) = &*self.link.lock() {
            let _ = h.logout("");
        }
    }

    /// The session ended for good: end every open request and trade.
    fn finish(&self) {
        *self.link.lock() = None;
        // Dropping the senders fails each waiting call with Disconnected.
        let book = std::mem::take(&mut *self.book.lock());
        for cell in book.trades.values() {
            cell.state.lock().closed = true;
            cell.changed.send_replace(());
        }
        self.closed.send_replace(true);
    }
}

/// Owner of the connection: the session ends with the last [`Client`].
struct Closer(Arc<Inner>);

impl Drop for Closer {
    fn drop(&mut self) {
        self.0.close();
    }
}

/// A logged-on FIX session with IB. Cheap to clone; every clone shares the
/// session, which logs out on [`Client::close`] or when the last clone is
/// dropped.
#[derive(Clone)]
pub struct Client {
    inner: Arc<Inner>,
    _closer: Arc<Closer>,
}

impl std::fmt::Debug for Client {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Client")
            .field("account", &self.inner.account)
            .field("connected", &self.is_connected())
            .finish()
    }
}

impl Client {
    /// Start a session with IB's FIX gateway at `address` (`host:port`).
    /// Set the CompIDs, account and other options on the returned
    /// [`Connect`], then await it.
    pub fn connect(address: &str) -> Connect {
        Connect {
            address: address.into(),
            sender_comp_id: String::new(),
            target_comp_id: "IB".into(),
            sender_sub_id: None,
            target_sub_id: None,
            on_behalf_of: None,
            account: String::new(),
            tls: None,
            store: None,
            heartbeat: Duration::from_secs(30),
            reset_on_logon: false,
            compression: false,
            timeout: Duration::from_secs(10),
            request_timeout: Some(Duration::from_secs(60)),
            reconnect: None,
            sender_location_id: None,
            logon_fields: Vec::new(),
            max_latency: Some(Duration::from_secs(120)),
        }
    }

    /// The IB account that orders, cancels and status requests go to
    /// (tag 1) when the order sets none.
    pub fn account(&self) -> &str {
        &self.inner.account
    }

    /// True while the session is logged on; false as soon as
    /// [`Client::close`] returns.
    pub fn is_connected(&self) -> bool {
        !self.inner.closing.load(Ordering::Relaxed) && self.inner.link.lock().is_some()
    }

    /// Log out. Open streams end and waiting calls fail.
    pub fn close(&self) {
        self.inner.close();
    }

    pub fn orders(&self) -> Orders<'_> {
        Orders { inner: &self.inner }
    }

    pub fn allocations(&self) -> Allocations<'_> {
        Allocations { inner: &self.inner }
    }

    /// IB's bulletins (35=B) from now on, when the session is set up for them.
    pub fn bulletins(&self) -> Feed<Bulletin> {
        Feed::new(&self.inner.bulletins, &self.inner.closed)
    }

    /// Every ExecutionReport from now on: of this client's orders, of
    /// orders placed in TWS or by an earlier process, liquidations, and the
    /// reports of a drop-copy session.
    pub fn reports(&self) -> Feed<ExecutionReport> {
        Feed::new(&self.inner.reports, &self.inner.closed)
    }

    /// Every application message IB sends, from now on.
    pub fn messages(&self) -> Feed<Message> {
        Feed::new(&self.inner.messages, &self.inner.closed)
    }

    /// Send any application message; the session adds the header. Use it
    /// for what this API does not cover; IB rejects message types other
    /// than D, F, G, H, J, AB and AC.
    pub fn send(&self, message: Message) -> Result<()> {
        self.inner.send(message)
    }
}

/// Options of a FIX session; await it to log on.
#[derive(Clone)]
pub struct Connect {
    address: String,
    sender_comp_id: String,
    target_comp_id: String,
    sender_sub_id: Option<String>,
    target_sub_id: Option<String>,
    on_behalf_of: Option<(String, Option<String>)>,
    account: String,
    tls: Option<(String, Arc<rustls::ClientConfig>)>,
    store: Option<PathBuf>,
    heartbeat: Duration,
    reset_on_logon: bool,
    compression: bool,
    timeout: Duration,
    request_timeout: Option<Duration>,
    reconnect: Option<Duration>,
    sender_location_id: Option<String>,
    logon_fields: Vec<(u32, String)>,
    max_latency: Option<Duration>,
}

impl std::fmt::Debug for Connect {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Connect")
            .field("address", &self.address)
            .field("sender_comp_id", &self.sender_comp_id)
            .field("target_comp_id", &self.target_comp_id)
            .field("account", &self.account)
            .field("tls", &self.tls.as_ref().map(|(name, _)| name))
            .field("store", &self.store)
            .finish_non_exhaustive()
    }
}

impl Connect {
    /// SenderCompID (49): your IB user name, unless IB agreed another value.
    pub fn sender_comp_id(mut self, id: &str) -> Self {
        self.sender_comp_id = id.into();
        self
    }

    /// TargetCompID (56), default "IB".
    pub fn target_comp_id(mut self, id: &str) -> Self {
        self.target_comp_id = id.into();
        self
    }

    pub fn sender_sub_id(mut self, id: &str) -> Self {
        self.sender_sub_id = Some(id.into());
        self
    }

    pub fn target_sub_id(mut self, id: &str) -> Self {
        self.target_sub_id = Some(id.into());
        self
    }

    /// OnBehalfOfCompID (115) and OnBehalfOfSubID (116) on every message,
    /// for a service bureau that sends for its clients.
    pub fn on_behalf_of(mut self, comp_id: &str, sub_id: Option<&str>) -> Self {
        self.on_behalf_of = Some((comp_id.into(), sub_id.map(Into::into)));
        self
    }

    /// The IB account for orders, cancels and status requests (tag 1).
    /// Required: IB rejects orders without it.
    pub fn account(mut self, account: &str) -> Self {
        self.account = account.into();
        self
    }

    /// Connect over TLS; `server_name` must be in the certificate that IB
    /// (or your stunnel) presents, and `config` holds the trusted roots.
    pub fn tls(mut self, server_name: &str, config: Arc<rustls::ClientConfig>) -> Self {
        self.tls = Some((server_name.into(), config));
        self
    }

    /// Keep sequence numbers and sent messages in `path` (and
    /// `<path>.msgs`), so a restarted process continues the session and can
    /// resend what IB missed. Without it they live in memory for the life
    /// of the client.
    pub fn store(mut self, path: impl Into<PathBuf>) -> Self {
        self.store = Some(path.into());
        self
    }

    /// HeartBtInt (108), default 30 s; IB may answer with another interval.
    pub fn heartbeat(mut self, interval: Duration) -> Self {
        self.heartbeat = interval;
        self
    }

    /// Log on with ResetSeqNumFlag (141=Y): both sequences start at 1.
    pub fn reset_on_logon(mut self, reset: bool) -> Self {
        self.reset_on_logon = reset;
        self
    }

    /// Send FIXCOMP (zlib) blocks; IB enables compression per session.
    pub fn compression(mut self, compression: bool) -> Self {
        self.compression = compression;
        self
    }

    /// Time allowed for the connection and the logon (default 10 s).
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Time allowed for each request (default 60 s); `None` waits forever.
    pub fn request_timeout(mut self, timeout: Option<Duration>) -> Self {
        self.request_timeout = timeout;
        self
    }

    /// When the session drops, log on again after `delay` (and again,
    /// until it works or the client closes). Trades keep their state, and
    /// the resend of what was missed updates them.
    pub fn reconnect(mut self, delay: Duration) -> Self {
        self.reconnect = Some(delay);
        self
    }

    /// SenderLocationID (142) for orders that set none; IB requires it on
    /// futures (for example "US,NY").
    pub fn sender_location_id(mut self, location: &str) -> Self {
        self.sender_location_id = Some(location.into());
        self
    }

    /// Extra tags on the Logon (35=A), for example IB's 553 (Username) and
    /// 554 (Password) when IB asks for them, or tags IB agreed for the
    /// session.
    pub fn logon_fields(mut self, fields: Vec<(u32, String)>) -> Self {
        self.logon_fields = fields;
        self
    }

    /// The largest accepted difference between IB's SendingTime (52) and
    /// the local clock (default 120 s); a message outside it ends the
    /// session. `None` skips the check.
    pub fn max_latency(mut self, latency: Option<Duration>) -> Self {
        self.max_latency = latency;
        self
    }

    fn session_config(&self) -> SessionConfig {
        let mut cfg = SessionConfig::initiator(&self.sender_comp_id, &self.target_comp_id);
        cfg.sender_sub_id = self.sender_sub_id.clone();
        cfg.target_sub_id = self.target_sub_id.clone();
        if let Some((comp_id, sub_id)) = &self.on_behalf_of {
            cfg.on_behalf_of_comp_id = Some(comp_id.clone());
            cfg.on_behalf_of_sub_id = sub_id.clone();
        }
        cfg.heartbeat_interval = self.heartbeat;
        cfg.reset_on_logon = self.reset_on_logon;
        cfg.compression = self.compression;
        cfg.logon_fields = self.logon_fields.clone();
        cfg.max_latency = self.max_latency;
        cfg
    }

    /// Open the connection and wait until the session is logged on.
    async fn open(
        &self,
        store: &SharedStore,
    ) -> Result<(FixHandle, mpsc::UnboundedReceiver<FixEvent>)> {
        let logon = async {
            let cfg = self.session_config();
            let store = Box::new(SharedStore(store.0.clone()));
            let connected = match &self.tls {
                Some((name, tls)) => {
                    transport::connect_tls(&self.address, name, tls.clone(), cfg, store).await
                }
                None => transport::connect(&self.address, cfg, store).await,
            };
            let (handle, mut events) = connected.map_err(|source| Error::Connect {
                address: self.address.clone(),
                source,
            })?;
            loop {
                match events.recv().await {
                    Some(FixEvent::Session(SessionEvent::LoggedOn)) => return Ok((handle, events)),
                    Some(FixEvent::Disconnected(reason)) => return Err(Error::Logon(reason)),
                    None => return Err(Error::Logon("the session task ended".into())),
                    Some(_) => {}
                }
            }
        };
        tokio::time::timeout(self.timeout, logon)
            .await
            .unwrap_or_else(|_| {
                Err(Error::Logon(format!(
                    "no connection and Logon reply within {:?}; on a slow link, set a longer connect timeout",
                    self.timeout
                )))
            })
    }

    async fn run(self) -> Result<Client> {
        if self
            .address
            .rsplit_once(':')
            .is_none_or(|(host, port)| host.is_empty() || port.parse::<u16>().is_err())
        {
            return Err(Error::Invalid(format!(
                "the address {:?} is not host:port; give the host and port of IB's FIX gateway, for example \"127.0.0.1:4101\"",
                self.address
            )));
        }
        if self.sender_comp_id.is_empty() {
            return Err(Error::Invalid(
                "the connect options have no SenderCompID, but IB needs it to log on; set the sender comp id to your IB user name (or the value IB agreed for the session)".into(),
            ));
        }
        if self.account.is_empty() {
            return Err(Error::Invalid(
                "the connect options have no account, but IB requires Account (tag 1) on orders, cancels and status requests; set the account to your IB account id, for example U1234567".into(),
            ));
        }
        let store = SharedStore(Arc::new(Mutex::new(match &self.store {
            Some(path) => Box::new(FileStore(path.clone())) as Box<dyn SeqStore>,
            None => Box::new(KeptStore::default()),
        })));
        let (handle, events) = self.open(&store).await?;
        let started = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        let inner = Arc::new(Inner {
            account: self.account.clone(),
            sender_location_id: self.sender_location_id.clone(),
            request_timeout: self.request_timeout,
            id_prefix: format!("{started:x}."),
            next_id: AtomicU64::new(1),
            link: Mutex::new(Some(handle)),
            closing: AtomicBool::new(false),
            closed: watch::channel(false).0,
            book: Mutex::new(Book::default()),
            bulletins: broadcast::channel(256).0,
            reports: broadcast::channel(4096).0,
            acks: broadcast::channel(256).0,
            messages: broadcast::channel(4096).0,
        });
        tokio::spawn(drive(inner.clone(), self, store, events));
        Ok(Client {
            _closer: Arc::new(Closer(inner.clone())),
            inner,
        })
    }
}

impl IntoFuture for Connect {
    type Output = Result<Client>;
    type IntoFuture = Pin<Box<dyn Future<Output = Result<Client>> + Send>>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(self.run())
    }
}

/// Route messages to the client, and log on again when the session drops
/// and [`Connect::reconnect`] is set.
async fn drive(
    inner: Arc<Inner>,
    connect: Connect,
    store: SharedStore,
    mut events: mpsc::UnboundedReceiver<FixEvent>,
) {
    loop {
        let reason = loop {
            match events.recv().await {
                Some(FixEvent::App(m)) => inner.on_message(m),
                Some(FixEvent::Session(SessionEvent::Reject(m))) => {
                    tracing::warn!(?m, "IB rejected a message at the session level (35=3)");
                }
                Some(FixEvent::Session(_)) => {}
                Some(FixEvent::Disconnected(reason)) => break reason,
                None => break "the session task ended".to_string(),
            }
        };
        *inner.link.lock() = None;
        let delay = match connect.reconnect {
            Some(d) if !inner.closing.load(Ordering::Relaxed) => d,
            _ => {
                tracing::info!(%reason, "FIX session ended");
                inner.finish();
                return;
            }
        };
        tracing::warn!(%reason, ?delay, "FIX session lost; logging on again");
        events = loop {
            tokio::time::sleep(delay).await;
            if inner.closing.load(Ordering::Relaxed) {
                inner.finish();
                return;
            }
            match connect.open(&store).await {
                Ok((handle, events)) => {
                    *inner.link.lock() = Some(handle);
                    break events;
                }
                Err(e) => tracing::warn!(error = %e, "FIX logon failed; trying again"),
            }
        };
    }
}

/// One store for every connection of a client, so sequence numbers and
/// sent messages carry over a reconnect.
struct SharedStore(Arc<Mutex<Box<dyn SeqStore>>>);

impl SeqStore for SharedStore {
    fn load(&mut self) -> (u64, u64) {
        self.0.lock().load()
    }
    fn save(&mut self, next_out: u64, next_in: u64) {
        self.0.lock().save(next_out, next_in);
    }
    fn save_message(&mut self, raw: &[u8]) {
        self.0.lock().save_message(raw);
    }
    fn load_messages(&mut self) -> Vec<Vec<u8>> {
        self.0.lock().load_messages()
    }
    fn reset(&mut self) {
        self.0.lock().reset();
    }
}

/// The default store: in memory, and unlike `MemoryStore` it keeps the
/// sent messages. Without them a reconnect would answer IB's
/// ResendRequest with a gap fill, and IB would never see an order sent
/// just before the drop.
struct KeptStore {
    next: (u64, u64),
    messages: Vec<Vec<u8>>,
}

impl Default for KeptStore {
    fn default() -> Self {
        KeptStore {
            next: (1, 1),
            messages: Vec::new(),
        }
    }
}

impl SeqStore for KeptStore {
    fn load(&mut self) -> (u64, u64) {
        self.next
    }
    fn save(&mut self, next_out: u64, next_in: u64) {
        self.next = (next_out, next_in);
    }
    fn save_message(&mut self, raw: &[u8]) {
        self.messages.push(raw.to_vec());
    }
    fn load_messages(&mut self) -> Vec<Vec<u8>> {
        self.messages.clone()
    }
    fn reset(&mut self) {
        self.messages.clear();
    }
}

/// A stream of what IB sends; see [`Client::bulletins`]. A reader that
/// falls far behind skips the oldest items. It ends when the session closes.
#[derive(Debug)]
pub struct Feed<T> {
    rx: broadcast::Receiver<T>,
    closed: watch::Receiver<bool>,
}

impl<T: Clone> Feed<T> {
    fn new(tx: &broadcast::Sender<T>, closed: &watch::Sender<bool>) -> Self {
        Feed {
            rx: tx.subscribe(),
            closed: closed.subscribe(),
        }
    }

    pub async fn next(&mut self) -> Option<T> {
        loop {
            tokio::select! {
                biased;
                item = self.rx.recv() => match item {
                    Ok(item) => return Some(item),
                    Err(broadcast::error::RecvError::Lagged(n)) => {
                        tracing::warn!(skipped = n, "a FIX feed reader fell behind");
                    }
                    Err(broadcast::error::RecvError::Closed) => return None,
                },
                _ = self.closed.wait_for(|c| *c) => return self.rx.try_recv().ok(),
            }
        }
    }
}

/// Orders; see [`Client::orders`].
#[derive(Clone, Copy)]
pub struct Orders<'a> {
    inner: &'a Arc<Inner>,
}

impl Orders<'_> {
    /// Send a new order (35=D). The returned [`Trade`] follows it until it
    /// is done. The order's account defaults to [`Client::account`].
    pub fn place(&self, contract: &Contract, order: Order) -> Result<Trade> {
        self.place_with(contract, order, Extras::default())
    }

    /// [`Orders::place`] with the IB tags that have no TWS `Order` field.
    pub fn place_with(&self, contract: &Contract, order: Order, extras: Extras) -> Result<Trade> {
        let (order, extras) = self.inner.prepare(order, extras);
        let id = self.inner.next_id();
        let m = extras.new_order(&id, contract, &order)?;
        let state = TradeState::new(contract, order, false, extras, &id);
        self.inner.open_trade(id, state, m)
    }

    /// Send a combo order (35=AB): `contract` is the combo (symbol,
    /// exchange, currency), each [`Leg`] has its own side. IB reads the
    /// price as a debit (positive) or credit (negative) and recommends a
    /// BUY with the sides on the legs. IB must send combo-level reports
    /// (not only leg reports) for the trade to follow the order.
    pub fn place_combo(
        &self,
        contract: &Contract,
        legs: &[Leg],
        order: Order,
        extras: Extras,
    ) -> Result<Trade> {
        let (order, extras) = self.inner.prepare(order, extras);
        let id = self.inner.next_id();
        let m = extras.new_combo(&id, contract, legs, &order)?;
        let state = TradeState::new(contract, order, true, extras, &id);
        self.inner.open_trade(id, state, m)
    }

    /// Exercise or lapse an option position (35=D with 6809 and 8012). IB
    /// enables this per session and specifies the side, order type and
    /// price that `order` carries; IB takes only irrevocable lapses.
    pub fn exercise(
        &self,
        contract: &Contract,
        order: Order,
        kind: ExerciseType,
        revocable: bool,
    ) -> Result<Trade> {
        let (order, extras) = self.inner.prepare(order, Extras::default());
        let id = self.inner.next_id();
        let m = extras.new_exercise(&id, contract, &order, kind, revocable)?;
        let state = TradeState::new(contract, order, false, extras, &id);
        self.inner.open_trade(id, state, m)
    }

    /// The margin and commission effect of `order` without placing it
    /// (what-if, 6091=1). Fails with [`Error::OrderRejected`] when IB
    /// rejects the preview.
    pub async fn preview(&self, contract: &Contract, mut order: Order) -> Result<WhatIf> {
        order.what_if = true;
        let (order, extras) = self.inner.prepare(order, Extras::default());
        let id = self.inner.next_id();
        let m = extras.new_order(&id, contract, &order)?;
        let (tx, rx) = oneshot::channel();
        self.inner
            .book
            .lock()
            .requests
            .insert(id.clone(), Request::Preview { tx });
        if let Err(e) = self.inner.send(m) {
            self.inner.book.lock().requests.remove(&id);
            return Err(e);
        }
        self.inner
            .wait("the what-if preview", rx, |b| {
                b.requests.remove(&id);
            })
            .await
    }

    /// Every open order of the account (35=H with ClOrdID `*`), also those
    /// placed in TWS or by an earlier process. Each is a [`Trade`] that
    /// follows the order from now on.
    pub async fn status(&self) -> Result<Vec<Trade>> {
        let (tx, rx) = oneshot::channel();
        let first = {
            let mut book = self.inner.book.lock();
            let q = book.status.get_or_insert_with(StatusQuery::default);
            q.waiters.push(tx);
            q.waiters.len() == 1
        };
        // Callers that come while a status request is open share its answer.
        if first
            && let Err(e) = self
                .inner
                .send(ib::order_status_request(&self.inner.account, "*"))
        {
            self.inner.book.lock().status = None;
            return Err(e);
        }
        let cells = self
            .inner
            .wait("the order status request", rx, |b| b.status = None)
            .await?;
        Ok(cells
            .into_iter()
            .map(|cell| Trade {
                inner: self.inner.clone(),
                cell,
            })
            .collect())
    }

    /// The orders of this client that are not done, without asking IB.
    pub fn open(&self) -> Vec<Trade> {
        let book = self.inner.book.lock();
        let mut cells: Vec<&Arc<TradeCell>> = Vec::new();
        for cell in book.trades.values() {
            if !cell.state.lock().status.is_done() && !cells.iter().any(|c| Arc::ptr_eq(c, cell)) {
                cells.push(cell);
            }
        }
        cells
            .into_iter()
            .map(|cell| Trade {
                inner: self.inner.clone(),
                cell: cell.clone(),
            })
            .collect()
    }
}

/// A placed order. Cheap to clone; every clone follows the same order.
#[derive(Clone)]
pub struct Trade {
    inner: Arc<Inner>,
    cell: Arc<TradeCell>,
}

impl std::fmt::Debug for Trade {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let t = self.cell.state.lock();
        f.debug_struct("Trade")
            .field("cl_ord_id", &t.current)
            .field("symbol", &t.contract.symbol)
            .field("status", &t.status)
            .finish()
    }
}

impl Trade {
    /// The ClOrdID that IB last accepted for this order.
    pub fn cl_ord_id(&self) -> String {
        self.cell.state.lock().current.clone()
    }

    /// Every ClOrdID of the order, first to last: the order, then each
    /// modify and cancel request.
    pub fn cl_ord_ids(&self) -> Vec<String> {
        self.cell.state.lock().chain.clone()
    }

    /// IB's OrderID (37); empty until IB acknowledges the order.
    pub fn order_id(&self) -> String {
        self.cell.state.lock().order_id.clone()
    }

    pub fn contract(&self) -> Contract {
        self.cell.state.lock().contract.clone()
    }

    /// The order as IB last accepted it.
    pub fn order(&self) -> Order {
        self.cell.state.lock().order.clone()
    }

    pub fn status(&self) -> TradeStatus {
        self.cell.state.lock().status
    }

    pub fn filled(&self) -> f64 {
        self.cell.state.lock().filled
    }

    pub fn remaining(&self) -> f64 {
        self.cell.state.lock().remaining
    }

    /// The average price of the fills so far.
    pub fn avg_fill_price(&self) -> Option<f64> {
        let t = self.cell.state.lock();
        (t.filled > 0.0).then_some(t.avg_price)
    }

    pub fn fills(&self) -> Vec<Fill> {
        self.cell.state.lock().fills.clone()
    }

    /// Every ExecutionReport of this order, first to last.
    pub fn reports(&self) -> Vec<ExecutionReport> {
        self.cell.state.lock().reports.clone()
    }

    /// The final status, or the rejection, once the order is done.
    fn outcome(&self) -> Option<Result<TradeStatus>> {
        let t = self.cell.state.lock();
        if !t.status.is_done() {
            return t.closed.then_some(Err(Error::Disconnected("the order")));
        }
        Some(match &t.rejection {
            Some((code, message)) => Err(Error::OrderRejected {
                cl_ord_id: t.current.clone(),
                code: *code,
                message: message.clone(),
            }),
            None => Ok(t.status),
        })
    }

    /// Wait until the order is done: [`TradeStatus::Filled`] or
    /// [`TradeStatus::Cancelled`]. Fails with [`Error::OrderRejected`] when
    /// IB rejected it.
    pub async fn done(&self) -> Result<TradeStatus> {
        let mut changed = self.cell.changed.subscribe();
        loop {
            changed.borrow_and_update();
            if let Some(outcome) = self.outcome() {
                return outcome;
            }
            if changed.changed().await.is_err() {
                return Err(Error::Disconnected("the order"));
            }
        }
    }

    /// Every status change and fill of this order since it was placed, in
    /// order, then new ones as they arrive. The updates end after the order
    /// is done or the session closes.
    pub fn updates(&self) -> TradeUpdates {
        TradeUpdates {
            cell: self.cell.clone(),
            changed: self.cell.changed.subscribe(),
            seen: 0,
        }
    }

    /// Send `order` as the new version of this order (35=G, or 35=AC for a
    /// combo) with a new ClOrdID, and wait for IB's answer. Start from
    /// [`Trade::order`]. IB changes quantity, prices, DAY/GTC, expiry, order
    /// reference and adjustable stops; combos only quantity and price.
    ///
    /// Fails with [`Error::CancelRejected`] when IB refuses (35=9); the
    /// order then works on unchanged.
    pub async fn modify(&self, order: Order) -> Result<()> {
        let id = self.inner.next_id();
        let (order, m) = {
            let t = self.cell.state.lock();
            let (order, _) = self.inner.prepare(order, Extras::default());
            let mut m = if t.combo {
                ib::multileg_cancel_replace(&t.current, &id, &t.contract, &order)?
            } else {
                ib::cancel_replace(&t.current, &id, &t.contract, &order)?
            };
            // IB repeats the parent ClOrdID on modifies of child orders, and
            // the CME rules want 142 on every message of a futures order.
            if let Some(p) = &t.extras.parent {
                m.push(tags::PARENT_CLIENT_ID, p);
            }
            if let Some(l) = &t.extras.sender_location_id {
                m.push(tags::SENDER_LOCATION_ID, l);
            }
            (order, m)
        };
        let (tx, rx) = oneshot::channel();
        self.request(
            &id,
            Request::Modify {
                trade: self.cell.clone(),
                order: Box::new(order),
                tx,
            },
            m,
        )?;
        self.inner
            .wait("the modify", rx, |b| {
                b.requests.remove(&id);
            })
            .await
    }

    /// Pause the order (a modify with 6521=1); [`Trade::resume`] starts it again.
    pub async fn pause(&self) -> Result<()> {
        let mut order = self.order();
        order.deactivate = true;
        self.modify(order).await
    }

    pub async fn resume(&self) -> Result<()> {
        let mut order = self.order();
        order.deactivate = false;
        self.modify(order).await
    }

    /// Ask IB to cancel the order (35=F) and wait until it is cancelled.
    /// Fails with [`Error::CancelRejected`] when IB refuses (35=9), for
    /// example when the order filled first.
    pub async fn cancel(&self) -> Result<()> {
        let id = self.inner.next_id();
        let m = {
            let t = self.cell.state.lock();
            if t.status == TradeStatus::Cancelled {
                return Ok(());
            }
            ib::cancel_request(
                &t.current,
                &id,
                &t.order.account,
                &t.contract,
                &t.order.action,
                t.order.total_quantity,
            )?
        };
        let (tx, rx) = oneshot::channel();
        self.request(
            &id,
            Request::Cancel {
                trade: self.cell.clone(),
                tx,
            },
            m,
        )?;
        self.inner
            .wait("the cancel", rx, |b| {
                b.requests.remove(&id);
            })
            .await
    }

    /// Ask IB for the status of this order (35=H) and wait for the answer.
    pub async fn refresh(&self) -> Result<TradeStatus> {
        let (id, account) = {
            let t = self.cell.state.lock();
            (t.current.clone(), t.order.account.clone())
        };
        let (tx, rx) = oneshot::channel();
        self.inner
            .book
            .lock()
            .refreshes
            .entry(id.clone())
            .or_default()
            .push(tx);
        if let Err(e) = self.inner.send(ib::order_status_request(&account, &id)) {
            self.inner.book.lock().refreshes.remove(&id);
            return Err(e);
        }
        self.inner
            .wait("the order status request", rx, |b| {
                b.refreshes.remove(&id);
            })
            .await
    }

    /// Register a modify or cancel under its ClOrdID, then send it.
    fn request(&self, id: &str, request: Request, m: Message) -> Result<()> {
        {
            let mut book = self.inner.book.lock();
            book.requests.insert(id.into(), request);
            book.trades.insert(id.into(), self.cell.clone());
        }
        self.cell.state.lock().chain.push(id.into());
        if let Err(e) = self.inner.send(m) {
            let mut book = self.inner.book.lock();
            book.requests.remove(id);
            book.trades.remove(id);
            self.cell.state.lock().chain.retain(|c| c != id);
            return Err(e);
        }
        Ok(())
    }
}

/// See [`Trade::updates`].
pub struct TradeUpdates {
    cell: Arc<TradeCell>,
    changed: watch::Receiver<()>,
    seen: usize,
}

impl std::fmt::Debug for TradeUpdates {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TradeUpdates")
            .field("seen", &self.seen)
            .finish()
    }
}

impl TradeUpdates {
    pub async fn next(&mut self) -> Option<TradeUpdate> {
        loop {
            self.changed.borrow_and_update();
            {
                let t = self.cell.state.lock();
                if let Some(update) = t.log.get(self.seen) {
                    self.seen += 1;
                    return Some(update.clone());
                }
                if t.status.is_done() || t.closed {
                    return None;
                }
            }
            self.changed.changed().await.ok()?;
        }
    }
}

/// A post-trade allocation between clearing brokers (35=J).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Allocation {
    pub contract: Contract,
    /// BUY, SELL or SSHORT.
    pub action: String,
    /// All shares allocated (53).
    pub quantity: f64,
    /// The average price of all fills in the symbol and side (6).
    pub avg_price: f64,
    /// YYYYMMDD (75).
    pub trade_date: String,
    /// `(clearing broker, quantity)` pairs (79, 80).
    pub brokers: Vec<(String, f64)>,
}

/// Post-trade allocations; see [`Client::allocations`].
#[derive(Clone, Copy)]
pub struct Allocations<'a> {
    inner: &'a Arc<Inner>,
}

impl Allocations<'_> {
    /// Send a new allocation and wait for IB's first ack, usually
    /// [`AllocStatus::Received`]; IB accepts or rejects it after the
    /// allocation deadline, on [`Allocations::acks`]. Fails with
    /// [`Error::AllocationRejected`] when IB rejects it at once.
    pub async fn send(&self, allocation: &Allocation) -> Result<AllocationAck> {
        self.instruct(AllocTransType::New, None, allocation).await
    }

    /// Replace the allocation `alloc_id` (before the deadline).
    pub async fn replace(&self, alloc_id: &str, allocation: &Allocation) -> Result<AllocationAck> {
        self.instruct(AllocTransType::Replace, Some(alloc_id), allocation)
            .await
    }

    /// Cancel the allocation `alloc_id` (before the deadline).
    pub async fn cancel(&self, alloc_id: &str, allocation: &Allocation) -> Result<AllocationAck> {
        self.instruct(AllocTransType::Cancel, Some(alloc_id), allocation)
            .await
    }

    /// Every AllocationAck (35=P) from now on, also the accept or reject
    /// that IB sends after the deadline.
    pub fn acks(&self) -> Feed<AllocationAck> {
        Feed::new(&self.inner.acks, &self.inner.closed)
    }

    async fn instruct(
        &self,
        kind: AllocTransType,
        reference: Option<&str>,
        a: &Allocation,
    ) -> Result<AllocationAck> {
        let id = self.inner.next_id();
        let brokers: Vec<(&str, f64)> = a.brokers.iter().map(|(b, q)| (b.as_str(), *q)).collect();
        let m = ib::allocation_instruction(
            &id,
            kind,
            reference,
            &self.inner.account,
            &a.contract,
            &a.action,
            a.quantity,
            a.avg_price,
            &a.trade_date,
            &brokers,
        )?;
        let (tx, rx) = oneshot::channel();
        self.inner.book.lock().allocations.insert(id.clone(), tx);
        if let Err(e) = self.inner.send(m) {
            self.inner.book.lock().allocations.remove(&id);
            return Err(e);
        }
        self.inner
            .wait("the allocation", rx, |b| {
                b.allocations.remove(&id);
            })
            .await
    }
}
