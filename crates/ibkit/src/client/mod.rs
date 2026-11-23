//! The ibkit client: one connection to TWS or IB Gateway, grouped by what
//! you do with it.
//!
//! - [`Client::contracts`] turns a description (`AAPL`, a future month, an
//!   option strike) into the one contract IB means, or says why it cannot.
//! - [`Client::market`] gives quote snapshots and quote streams, order
//!   books, tick-by-tick data and five-second bars. A stream cancels its
//!   subscription when it is dropped.
//! - [`Client::history`] gives historical bars, ticks and trading sessions.
//! - [`Client::orders`] places orders. Each placed order is a [`Trade`]
//!   handle that you can wait on, read updates from, modify and cancel.
//!
//! Errors that TWS reports for a request fail that request; information
//! messages (such as 2104 "market data farm connection is OK") go to
//! `tracing` only.
//!
//! ```no_run
//! use ibkit::{Client, Order, Side, TradeStatus};
//! # async fn demo() -> ibkit::Result<()> {
//! let ib = Client::connect("127.0.0.1:7497").client_id(1).await?;
//! let aapl = ib.contracts().stock("AAPL").await?;
//! let quote = ib.market().quote(&aapl).await?;
//! println!("bid {:?} ask {:?}", quote.bid, quote.ask);
//!
//! let trade = ib.orders().place(&aapl, Order::limit(Side::Buy, 100.0, 150.0))?;
//! assert_eq!(trade.done().await?, TradeStatus::Filled);
//! # Ok(()) }
//! ```

mod account;
mod config;
mod connection;
mod orders;

pub use account::{
    Account, AccountSnapshot, AccountTag, AccountUpdate, AccountUpdateStream, AccountValue,
    AccountValueStream, ModelPositionStream, Pnl, PnlStream, PortfolioItem, Position,
    PositionStream,
};
pub use config::{
    ApiConfig, ApiPrecautions, ApiSettings, ConfigUpdate, ConfigUpdateResult, ConfigWarning,
    LockAndExitConfig, MessageConfig, OrdersConfig, SmartRoutingConfig, TwsConfig,
};
pub use connection::{LogLevel, UserInfo};
pub use orders::{
    CancelOptions, CompletedOrder, ExecutionFilter, ExerciseAction, ExerciseOptions, Fill,
    MarginImpact, OrderBound, OrderBoundStream, OrderPreview,
};

use crate::ib::{Error, IB, IbOptions, Result, StartupFetch};
use crate::state::{Event, FILL_LOG_PREFIX, RequestError, TickerHandle, TradeHandle};
use crate::ticker::Defaults;
use crate::trade::status;
use ibkit_tws::client::ConnectOptions;
use ibkit_tws::consts::is_warning_code;
use ibkit_tws::types::{Contract, ContractDescription, Order, OrderState};
use serde::{Deserialize, Serialize};
use std::future::{Future, IntoFuture};
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{broadcast, mpsc};

/// Whether a TWS error for a request ends that request or stream. ib_async
/// counts 321 ("Error validating request") as a warning; the new API does not.
pub(crate) fn ends_request(code: i32) -> bool {
    code == 321 || !is_warning_code(code)
}

mod contracts;
mod history;
mod market;
mod quote;
mod route;

pub use contracts::OptionChain;
pub use history::{
    Bar, BarSize, BarStream, BarStreamOptions, BarsRequest, History, Period, Schedule,
    ScheduleRequest, Session, TicksRequest, WhatToShow,
};
pub use market::{
    DepthExchange, DepthLevel, DepthOptions, DepthStream, GenericTick, Greeks, OrderBook,
    QuoteOptions, RealTimeBarOptions, SnapshotOptions, Tick, TickKind, TickOptions, TickStream,
};
pub use quote::{Dividends, Efp, Halt, Quote, RtTrade};
// --- services: scanner, news, advisor, WSH, display groups ---
mod advisor;
mod display_groups;
mod news;
mod scanner;
mod wsh;
pub use advisor::{Advisor, AdvisorData};
pub use display_groups::{
    DisplayGroupContract, DisplayGroupHandle, DisplayGroupStream, DisplayGroups,
};
pub use news::{
    Bulletin, BulletinKind, BulletinStream, News, NewsArticle, NewsHeadline, NewsTickStream,
};
pub use scanner::{ScanResult, ScanStream, Scanner, ScannerSubscription};
pub use wsh::{Wsh, WshEvents, WshFilter};
// --- services ---

/// A connection to TWS or IB Gateway. Cheap to clone; every clone shares
/// the connection, which closes when the last clone is dropped or on
/// [`Client::close`].
#[derive(Clone, Debug)]
pub struct Client {
    ib: IB,
}

impl Client {
    /// Start a connection to `address` (`host:port`). Set options on the
    /// returned [`Connect`], then await it.
    ///
    /// The usual ports: TWS 7497 (paper) and 7496 (live), IB Gateway 4002
    /// (paper) and 4001 (live).
    pub fn connect(address: &str) -> Connect {
        let parsed = address
            .rsplit_once(':')
            .and_then(|(host, port)| Some((host.trim_matches(['[', ']']), port.parse().ok()?)))
            .filter(|(host, _)| !host.is_empty());
        match parsed {
            Some((host, port)) => Connect::new(host, port),
            None => Connect {
                error: Some(format!(
                    "the address {address:?} is not host:port; give for example \"127.0.0.1:7497\" (TWS paper) or \"127.0.0.1:4002\" (IB Gateway paper)"
                )),
                ..Connect::new("", 0)
            },
        }
    }

    pub fn is_connected(&self) -> bool {
        self.ib.is_connected()
    }

    /// Close the connection after the requests already sent (a cancel, for
    /// example) have gone out, waiting at most one second for them. Open
    /// streams end and pending calls fail; [`Client::is_connected`] is false
    /// as soon as the close starts.
    pub async fn close(&self) {
        self.ib.client().close(Duration::from_secs(1)).await;
    }

    /// The accounts this login can trade.
    pub fn accounts(&self) -> Vec<String> {
        self.ib.managed_accounts()
    }

    /// The API version that TWS or IB Gateway speaks.
    pub fn server_version(&self) -> i32 {
        self.ib.client().server_version()
    }

    pub fn contracts(&self) -> Contracts<'_> {
        Contracts { ib: &self.ib }
    }

    pub fn market(&self) -> Market<'_> {
        Market { ib: &self.ib }
    }

    pub fn orders(&self) -> Orders<'_> {
        Orders { ib: &self.ib }
    }

    pub fn history(&self) -> History<'_> {
        History { ib: &self.ib }
    }

    /// The ib_async-style engine under this client, for requests that this
    /// API does not have yet.
    pub fn compat(&self) -> &IB {
        &self.ib
    }
}

/// Options of a connection; await it to connect.
#[derive(Clone, Debug)]
pub struct Connect {
    opts: IbOptions,
    market_data: MarketData,
    error: Option<String>,
}

impl Connect {
    /// Connect to `host` and `port`, with client id 1.
    pub fn new(host: &str, port: u16) -> Connect {
        Connect {
            opts: IbOptions {
                connect: ConnectOptions::new(host, port, 1),
                // A request that fails or gets no answer fails its call.
                raise_request_errors: true,
                validation_errors_end_requests: true,
                request_timeout: Some(Duration::from_secs(60)),
                // Orders::open and the fills of its trades read the open orders
                // and executions loaded here, so a failed load fails connect.
                // Account data is fetched by each Account call instead.
                raise_sync_errors: true,
                fetch: StartupFetch {
                    positions: false,
                    orders_open: true,
                    orders_complete: false,
                    account_updates: false,
                    sub_account_updates: false,
                    executions: true,
                },
                // Absent prices and sizes are NaN, which Quote turns into None.
                defaults: Defaults {
                    empty_price: f64::NAN,
                    empty_size: f64::NAN,
                },
                ..IbOptions::default()
            },
            market_data: MarketData::Live,
            error: None,
        }
    }

    /// The API client id (default 1). Each connection to one TWS needs its
    /// own; orders belong to the client id that placed them, and client id
    /// 0 also sees orders placed in TWS.
    pub fn client_id(mut self, client_id: i32) -> Self {
        self.opts.connect.client_id = client_id;
        self
    }

    /// Time allowed for the TCP connect, the API handshake and the startup
    /// load of open orders and executions (default 4 s each).
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.opts.connect.timeout = timeout;
        self
    }

    /// Time allowed for each request (default 60 s); `None` waits forever.
    pub fn request_timeout(mut self, timeout: Option<Duration>) -> Self {
        self.opts.request_timeout = timeout;
        self
    }

    /// Do not load open and completed orders at startup (for a read-only
    /// API login).
    pub fn readonly(mut self, readonly: bool) -> Self {
        self.opts.readonly = readonly;
        self
    }

    /// The account that [`Account`] calls use when they get an empty
    /// account; default the only account of the login.
    pub fn account(mut self, account: &str) -> Self {
        self.opts.account = account.into();
        self
    }

    /// Which market data to receive (default live).
    pub fn market_data(mut self, market_data: MarketData) -> Self {
        self.market_data = market_data;
        self
    }

    async fn run(self) -> Result<Client> {
        if let Some(error) = self.error {
            return Err(Error::Invalid(error));
        }
        let ib = IB::connect_with(self.opts).await?;
        let client = Client { ib };
        if self.market_data != MarketData::Live {
            client.market().set_data(self.market_data)?;
        }
        Ok(client)
    }
}

impl IntoFuture for Connect {
    type Output = Result<Client>;
    type IntoFuture = Pin<Box<dyn Future<Output = Result<Client>> + Send>>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(self.run())
    }
}

/// A short description of a contract for messages, such as `STK AAPL SMART USD`.
pub(crate) fn describe(c: &Contract) -> String {
    let strike = (c.strike != 0.0).then(|| c.strike.to_string());
    let con_id = (c.con_id != 0).then(|| format!("conId {}", c.con_id));
    [
        Some(c.sec_type.as_str()),
        Some(c.symbol.as_str()),
        Some(c.local_symbol.as_str()),
        Some(c.last_trade_date_or_contract_month.as_str()),
        strike.as_deref(),
        Some(c.right.as_str()),
        Some(c.exchange.as_str()),
        Some(c.currency.as_str()),
        con_id.as_deref(),
    ]
    .into_iter()
    .flatten()
    .filter(|s| !s.is_empty())
    .collect::<Vec<_>>()
    .join(" ")
}

// ---- contracts ------------------------------------------------------------

/// Contract lookup; see [`Client::contracts`].
#[derive(Clone, Copy, Debug)]
pub struct Contracts<'a> {
    ib: &'a IB,
}

impl Contracts<'_> {
    /// The one contract that `contract` describes, with its conId and the
    /// other fields IB fills in. A contract that already has a conId and an
    /// exchange is returned as it is, without a request.
    ///
    /// Fails with [`Error::ContractNotFound`] when IB knows no such
    /// contract, and with [`Error::AmbiguousContract`] (with the
    /// candidates) when several match.
    pub async fn resolve(&self, contract: &Contract) -> Result<Contract> {
        if contract.con_id != 0 && !contract.exchange.is_empty() {
            return Ok(contract.clone());
        }
        let details = match self.details(contract).await {
            Err(Error::Request(e)) if e.code == 200 => Vec::new(),
            other => other?,
        };
        let mut candidates: Vec<Contract> = details.into_iter().map(|d| d.contract).collect();
        if candidates.len() > 1 && !contract.sec_type.is_empty() {
            candidates.retain(|c| c.sec_type == contract.sec_type);
        }
        match candidates.len() {
            0 => Err(Error::ContractNotFound(describe(contract))),
            1 => {
                let mut c = candidates.remove(0);
                // IB answers with the listing exchange; keep SMART routing.
                if contract.exchange == "SMART" {
                    c.exchange = contract.exchange.clone();
                }
                Ok(c)
            }
            _ => Err(Error::AmbiguousContract {
                contract: describe(contract),
                candidates,
            }),
        }
    }

    /// The US stock `symbol`, SMART-routed in USD.
    pub async fn stock(&self, symbol: &str) -> Result<Contract> {
        self.resolve(&Contract::stock(symbol, "SMART", "USD")).await
    }

    /// Contracts whose symbol or company name starts with `pattern`.
    pub async fn search(&self, pattern: &str) -> Result<Vec<ContractDescription>> {
        self.ib.req_matching_symbols(pattern).await
    }
}

// ---- market data ----------------------------------------------------------

/// Which market data TWS sends. Delayed data needs no market data
/// subscription; frozen data is the last value from when the market closed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MarketData {
    #[default]
    Live,
    Frozen,
    Delayed,
    DelayedFrozen,
}

impl MarketData {
    /// The TWS market data type number.
    fn code(self) -> i32 {
        match self {
            Self::Live => 1,
            Self::Frozen => 2,
            Self::Delayed => 3,
            Self::DelayedFrozen => 4,
        }
    }

    fn from_code(code: i32) -> Self {
        match code {
            2 => Self::Frozen,
            3 => Self::Delayed,
            4 => Self::DelayedFrozen,
            _ => Self::Live,
        }
    }
}

/// Market data; see [`Client::market`].
#[derive(Clone, Copy, Debug)]
pub struct Market<'a> {
    ib: &'a IB,
}

impl Market<'_> {
    /// One snapshot of `contract`'s quote.
    pub async fn quote(&self, contract: &Contract) -> Result<Quote> {
        Ok(Quote::of(
            &self.ib.quote_snapshot(contract, false, &[]).await?,
        ))
    }

    /// Stream `contract`'s quote: [`QuoteStream::next`] gives the quote
    /// after each change. Dropping the stream cancels the subscription.
    /// One contract can have one open stream at a time.
    pub fn stream(&self, contract: &Contract) -> Result<QuoteStream> {
        // Subscribe to events before the request, so no update is missed.
        let events = self.ib.events();
        let (req_id, ticker) = self.ib.subscribe_quotes(contract, "", &[])?;
        Ok(QuoteStream {
            ib: self.ib.clone(),
            req_id,
            ticker,
            events,
            open: true,
        })
    }

    /// Which market data TWS sends from now on.
    pub fn set_data(&self, market_data: MarketData) -> Result<()> {
        self.ib.req_market_data_type(market_data.code())
    }
}

/// The quotes of one contract as they change; see [`Market::stream`].
///
/// A reader that falls behind gets the latest quote, not every
/// intermediate one.
#[derive(Debug)]
pub struct QuoteStream {
    ib: IB,
    req_id: i32,
    ticker: TickerHandle,
    events: broadcast::Receiver<Event>,
    open: bool,
}

impl QuoteStream {
    pub fn contract(&self) -> Contract {
        self.ticker.read().contract.clone()
    }

    /// The quote now, without waiting.
    pub fn latest(&self) -> Quote {
        Quote::of(&self.ticker)
    }

    /// The quote after its next change. `None` after [`QuoteStream::close`];
    /// an error when TWS refuses the subscription (for example 354, no
    /// market data permission), when it has data only for the underlying
    /// of a CFD ([`Error::MarketDataRerouted`]) or when the connection
    /// closes. The stream ends after an error.
    pub async fn next(&mut self) -> Option<Result<Quote>> {
        while self.open {
            let event = self.events.recv().await;
            // TWS's reroute has no event of its own; every packet ends with
            // an Update.
            let rerouted = matches!(event, Ok(Event::Update))
                .then(|| self.ib.state().reroutes.remove(&self.req_id))
                .flatten();
            if let Some((con_id, exchange)) = rerouted {
                let contract = describe(&self.contract());
                self.close();
                return Some(Err(Error::MarketDataRerouted {
                    what: "market data",
                    contract,
                    con_id,
                    exchange,
                }));
            }
            match event {
                Ok(Event::PendingTickers(tickers))
                    if tickers.iter().any(|t| Arc::ptr_eq(t, &self.ticker)) =>
                {
                    return Some(Ok(self.latest()));
                }
                Ok(Event::Error {
                    req_id,
                    code,
                    message,
                    ..
                }) if req_id == self.req_id && ends_request(code) => {
                    self.close();
                    return Some(Err(Error::Request(RequestError {
                        req_id,
                        code,
                        message,
                    })));
                }
                Ok(Event::Disconnected(_)) | Err(broadcast::error::RecvError::Closed) => {
                    self.open = false;
                    return Some(Err(Error::Disconnected("the quote stream")));
                }
                Err(broadcast::error::RecvError::Lagged(_)) => return Some(Ok(self.latest())),
                Ok(_) => {}
            }
        }
        None
    }

    /// Cancel the subscription. Dropping the stream does the same.
    pub fn close(&mut self) {
        if std::mem::take(&mut self.open) && self.ib.is_connected() {
            let contract = self.contract();
            if let Err(e) = self.ib.cancel_mkt_data(&contract) {
                tracing::warn!(error = %e, "cancelling the quote stream failed");
            }
        }
    }
}

impl Drop for QuoteStream {
    fn drop(&mut self) {
        self.close();
    }
}

// ---- orders ---------------------------------------------------------------

/// Buy or sell.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Side {
    Buy,
    Sell,
    /// TWS's `SSHORT`: a short sale that names its locate (`short_sale_slot`,
    /// `designated_location`); for institutional accounts.
    SellShort,
}

impl From<Side> for String {
    fn from(side: Side) -> String {
        match side {
            Side::Buy => "BUY",
            Side::Sell => "SELL",
            Side::SellShort => "SSHORT",
        }
        .into()
    }
}

/// Where an order is in its life.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TradeStatus {
    /// Sent, not yet acknowledged.
    PendingSubmit,
    /// Held by IB until its conditions are met (for example, outside
    /// regular trading hours).
    PreSubmitted,
    /// Working at the exchange.
    Submitted,
    /// A cancel was sent and is not confirmed yet.
    PendingCancel,
    /// Fully filled. Done.
    Filled,
    /// Cancelled by you, by IB, or rejected. Done.
    Cancelled,
    /// Not working, for example rejected by risk checks. Done.
    Inactive,
}

impl TradeStatus {
    fn from_tws(s: &str) -> Self {
        match s {
            status::PRE_SUBMITTED => Self::PreSubmitted,
            status::SUBMITTED | status::API_UPDATE | status::VALIDATION_ERROR => Self::Submitted,
            status::PENDING_CANCEL => Self::PendingCancel,
            status::FILLED => Self::Filled,
            status::CANCELLED | status::API_CANCELLED => Self::Cancelled,
            status::INACTIVE => Self::Inactive,
            _ => Self::PendingSubmit,
        }
    }

    pub fn is_done(self) -> bool {
        matches!(self, Self::Filled | Self::Cancelled | Self::Inactive)
    }
}

/// Orders; see [`Client::orders`].
#[derive(Clone, Copy, Debug)]
pub struct Orders<'a> {
    ib: &'a IB,
}

impl Orders<'_> {
    /// Send a new order. The returned [`Trade`] follows it until it is
    /// done.
    pub fn place(&self, contract: &Contract, order: Order) -> Result<Trade> {
        if order.order_id != 0 {
            return Err(Error::Invalid(format!(
                "the order has order id {}; place takes a new order (order id 0). To change a placed order, call modify on its Trade",
                order.order_id
            )));
        }
        let handle = self.ib.place_order(contract, order)?;
        Ok(Trade {
            ib: self.ib.clone(),
            handle,
        })
    }

    /// The orders of this client that are not done.
    pub fn open(&self) -> Vec<Trade> {
        let client_id = self.ib.client().client_id();
        self.ib
            .open_trades()
            .into_iter()
            .filter(|t| t.lock().order.client_id == client_id)
            .map(|handle| Trade {
                ib: self.ib.clone(),
                handle,
            })
            .collect()
    }

    /// Cancel every open order of every client and of TWS.
    pub fn cancel_all(&self) -> Result<()> {
        self.ib.req_global_cancel()
    }
}

/// A change to a [`Trade`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "type")]
pub enum TradeUpdate {
    Status { status: TradeStatus },
    Fill { fill: Box<Fill> },
}

/// A placed order. Cheap to clone; every clone follows the same order.
#[derive(Clone)]
pub struct Trade {
    ib: IB,
    handle: TradeHandle,
}

impl std::fmt::Debug for Trade {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let t = self.handle.lock();
        f.debug_struct("Trade")
            .field("order_id", &t.order.order_id)
            .field("contract", &describe(&t.contract))
            .field("status", &t.order_status.status)
            .finish()
    }
}

impl Trade {
    pub fn order_id(&self) -> i32 {
        self.handle.lock().order.order_id
    }

    pub fn contract(&self) -> Contract {
        self.handle.lock().contract.clone()
    }

    /// The order as last sent.
    pub fn order(&self) -> Order {
        self.handle.lock().order.clone()
    }

    pub fn status(&self) -> TradeStatus {
        TradeStatus::from_tws(&self.handle.lock().order_status.status)
    }

    pub fn filled(&self) -> f64 {
        self.handle.lock().filled()
    }

    pub fn remaining(&self) -> f64 {
        self.handle.lock().remaining()
    }

    /// The average price of the fills so far.
    pub fn avg_fill_price(&self) -> Option<f64> {
        let t = self.handle.lock();
        (t.order_status.filled > 0.0).then_some(t.order_status.avg_fill_price)
    }

    pub fn fills(&self) -> Vec<Fill> {
        self.handle.lock().fills.iter().map(Fill::from).collect()
    }

    /// The price of the last fill.
    pub fn last_fill_price(&self) -> Option<f64> {
        let t = self.handle.lock();
        (t.order_status.filled > 0.0).then_some(t.order_status.last_fill_price)
    }

    /// Why TWS holds the order, for example `locate` while it looks for
    /// shares to short.
    pub fn why_held(&self) -> Option<String> {
        let why = &self.handle.lock().order_status.why_held;
        (!why.is_empty()).then(|| why.clone())
    }

    /// The price that TWS capped the order at (TWS's `mktCapPrice`).
    pub fn market_cap_price(&self) -> Option<f64> {
        let price = self.handle.lock().order_status.mkt_cap_price;
        (price.is_finite() && price != 0.0 && price != f64::MAX).then_some(price)
    }

    /// TWS's advanced order reject JSON, when TWS rejected the order with
    /// one (it names the reasons and the precautions to change).
    pub fn advanced_reject(&self) -> Option<String> {
        let json = &self.handle.lock().advanced_error;
        (!json.is_empty()).then(|| json.clone())
    }

    /// The state TWS sent with the latest open order message: commission
    /// and margin estimates, the completed time and status, order
    /// allocations and rejection reasons. `None` until TWS sends one.
    pub fn order_state(&self) -> Option<OrderState> {
        self.handle.lock().order_state.clone()
    }

    /// The final status, or the rejection, once the order is done.
    fn outcome(&self) -> Option<Result<TradeStatus>> {
        let t = self.handle.lock();
        if !t.is_done() {
            return None;
        }
        let status = TradeStatus::from_tws(&t.order_status.status);
        // An error that ended the order is logged as Cancelled with its
        // code; 202 only confirms a cancel. Warnings (399, 404, ...) are
        // logged with their code too, but leave the order working.
        let rejection = (status != TradeStatus::Filled)
            .then(|| {
                t.log.iter().rev().find(|e| {
                    e.status == status::CANCELLED && e.error_code != 0 && e.error_code != 202
                })
            })
            .flatten();
        Some(match rejection {
            Some(entry) => Err(Error::OrderRejected {
                order_id: t.order.order_id,
                code: entry.error_code,
                message: entry.message.clone(),
            }),
            None => Ok(status),
        })
    }

    /// Wait until the order is done: [`TradeStatus::Filled`],
    /// [`TradeStatus::Cancelled`] or [`TradeStatus::Inactive`]. Fails
    /// with [`Error::OrderRejected`] when TWS rejected it.
    pub async fn done(&self) -> Result<TradeStatus> {
        let mut updates = self.updates();
        loop {
            if let Some(outcome) = self.outcome() {
                return outcome;
            }
            if updates.next().await.is_none() && self.outcome().is_none() {
                return Err(Error::Disconnected("the order"));
            }
        }
    }

    /// Every status change and fill of this order since it was placed, in
    /// the order they happened, then new ones as they arrive. The updates
    /// end after the order is done or the connection closes.
    pub fn updates(&self) -> TradeUpdates {
        // Subscribe before reading the log, so no later change is missed.
        let mut updates = TradeUpdates {
            handle: self.handle.clone(),
            batches: self.ib.event_batches(),
            queue: std::collections::VecDeque::new(),
            log_seen: 0,
            fills_seen: 0,
            last: None,
            done: false,
        };
        updates.read_log();
        updates
    }

    /// Send `order` as the new version of this order, for example with a
    /// new limit price or quantity. Start from [`Trade::order`].
    pub fn modify(&self, mut order: Order) -> Result<()> {
        self.check_own("modify")?;
        order.order_id = self.order_id();
        let contract = self.contract();
        self.ib.place_order(&contract, order).map(drop)
    }

    /// Ask TWS to cancel the order. [`Trade::done`] then gives
    /// [`TradeStatus::Cancelled`], or [`TradeStatus::Filled`] when the
    /// order filled first.
    pub fn cancel(&self) -> Result<()> {
        self.cancel_with(&CancelOptions::default())
    }

    /// [`Trade::cancel`] with the fields of `options` (manual cancel time,
    /// CME tagging).
    pub fn cancel_with(&self, options: &CancelOptions) -> Result<()> {
        self.check_own("cancel")?;
        let order = self.order();
        self.ib
            .cancel_order_with(&order, &options.to_tws())
            .map(drop)
    }

    /// TWS reads an order id in the id space of the connection's client, so
    /// a change to another client's order would act on a different order.
    fn check_own(&self, action: &str) -> Result<()> {
        let (owner, order_id) = {
            let t = self.handle.lock();
            (t.order.client_id, t.order.order_id)
        };
        let client_id = self.ib.client().client_id();
        if owner != client_id {
            return Err(Error::Invalid(format!(
                "order {order_id} belongs to client id {owner} and this connection has client id {client_id}; only the client that placed an order can {action} it. Connect with client id {owner} to {action} it, or cancel every order of every client (cancel all orders)"
            )));
        }
        Ok(())
    }
}

/// See [`Trade::updates`].
#[derive(Debug)]
pub struct TradeUpdates {
    handle: TradeHandle,
    batches: mpsc::UnboundedReceiver<Arc<[Event]>>,
    queue: std::collections::VecDeque<TradeUpdate>,
    /// Trade log entries and fills already turned into updates.
    log_seen: usize,
    fills_seen: usize,
    last: Option<TradeStatus>,
    done: bool,
}

impl TradeUpdates {
    pub async fn next(&mut self) -> Option<TradeUpdate> {
        loop {
            if let Some(update) = self.queue.pop_front() {
                return Some(update);
            }
            if self.done {
                return None;
            }
            let batch = self.batches.recv().await?;
            let mut changed = false;
            for event in batch.iter() {
                match event {
                    Event::OrderStatus(t)
                    | Event::OrderModify(t)
                    | Event::CancelOrder(t)
                    | Event::ExecDetails(t, _)
                        if Arc::ptr_eq(t, &self.handle) =>
                    {
                        changed = true;
                    }
                    Event::Disconnected(_) => self.done = true,
                    _ => {}
                }
            }
            if changed {
                self.read_log();
            }
        }
    }

    /// Queue the trade log entries written since the last read. The log
    /// holds every status change and fill in order; the events of one
    /// network packet arrive after all of its messages are applied.
    fn read_log(&mut self) {
        let t = self.handle.lock();
        for entry in &t.log[self.log_seen..] {
            if entry.error_code == 0 && entry.message.starts_with(FILL_LOG_PREFIX) {
                if let Some(fill) = t.fills.get(self.fills_seen) {
                    self.fills_seen += 1;
                    self.queue.push_back(TradeUpdate::Fill {
                        fill: Box::new(Fill::from(fill)),
                    });
                }
                continue;
            }
            let status = TradeStatus::from_tws(&entry.status);
            // A log entry without a new status (a modify, a filled amount).
            if self.last.replace(status) == Some(status) {
                continue;
            }
            self.done |= status.is_done();
            self.queue.push_back(TradeUpdate::Status { status });
        }
        self.log_seen = t.log.len();
        if self.done {
            // No more updates: stop the engine from queueing batches here.
            self.batches.close();
        }
    }
}
