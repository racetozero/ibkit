//! ibkit: an Interactive Brokers client for TWS and IB Gateway.
//!
//! [`Client`] connects and keeps the open orders current. Its methods are
//! grouped by what you do:
//! [`Client::contracts`], [`Client::market`] and [`Client::orders`].
//!
//! ```no_run
//! use ibkit::{Client, Order, Side};
//! # async fn demo() -> ibkit::Result<()> {
//! let ib = Client::connect("127.0.0.1:7497").await?;
//! let aapl = ib.contracts().stock("AAPL").await?;
//!
//! let mut quotes = ib.market().stream(&aapl)?;
//! while let Some(quote) = quotes.next().await {
//!     println!("{:?}", quote?.mid());
//! }
//!
//! let trade = ib.orders().place(&aapl, Order::limit(Side::Buy, 100.0, 150.0))?;
//! println!("{:?}", trade.done().await?);
//! # Ok(()) }
//! ```
//!
//! [`compat::ib_async`] is the ib_async / ib_insync interface (`IB` with
//! `req_*` methods and live `Ticker`s) that the Python compatibility layer
//! uses. The protocol client is [`tws`].

// The ib_async interface has many positional parameters, as TWS does.
#![allow(clippy::too_many_arguments)]

mod client;
mod ib;
mod objects;
mod order;
mod state;
mod ticker;
mod trade;

pub use client::{
    Bar, BarSize, BarStream, BarStreamOptions, BarsRequest, DepthExchange, DepthLevel,
    DepthOptions, DepthStream, Dividends, Efp, GenericTick, Greeks, Halt, History, OptionChain,
    OrderBook, Period, QuoteOptions, RealTimeBarOptions, RtTrade, Schedule, ScheduleRequest,
    Session, SnapshotOptions, Tick, TickKind, TickOptions, TickStream, TicksRequest, WhatToShow,
};
pub use client::{
    Client, Connect, Contracts, Market, MarketData, Orders, Quote, QuoteStream, Side, Trade,
    TradeStatus, TradeUpdate, TradeUpdates,
};
// --- account, orders and connection ---
pub use client::{
    Account, AccountSnapshot, AccountTag, AccountUpdate, AccountUpdateStream, AccountValue,
    AccountValueStream, ApiConfig, ApiPrecautions, ApiSettings, CancelOptions, CompletedOrder,
    ConfigUpdate, ConfigUpdateResult, ConfigWarning, ExecutionFilter, ExerciseAction,
    ExerciseOptions, Fill, LockAndExitConfig, LogLevel, MarginImpact, MessageConfig,
    ModelPositionStream, OrderBound, OrderBoundStream, OrderPreview, OrdersConfig, Pnl, PnlStream,
    PortfolioItem, Position, PositionStream, SmartRoutingConfig, TwsConfig, UserInfo,
};
pub use ibkit_tws::types::{FamilyCode, SoftDollarTier};
pub use ibkit_tws::{VerifyAnswer, VerifyChallenge};
// --- end account, orders and connection ---
// --- services ---
pub use client::{
    Advisor, AdvisorData, Bulletin, BulletinKind, BulletinStream, DisplayGroupContract,
    DisplayGroupHandle, DisplayGroupStream, DisplayGroups, News, NewsArticle, NewsHeadline,
    NewsTickStream, ScanResult, ScanStream, Scanner, ScannerSubscription, Wsh, WshEvents,
    WshFilter,
};
pub use ibkit_tws::types::NewsProvider;
// --- services ---
pub use ib::{Error, Result};
pub use ibkit_tws as tws;
pub use ibkit_tws::ErrorKind;
pub use ibkit_tws::types::{
    ComboLeg, Contract, ContractDescription, ContractDetails, Execution, Order, TagValue,
};
pub use ibkit_tws::types::{HistogramData, PriceIncrement, SmartComponent};

/// Interfaces of other Interactive Brokers libraries, on the same engine.
pub mod compat {
    /// The ib_async / ib_insync interface: [`IB`](ib_async::IB) with
    /// `req_*` methods, live [`Ticker`](ib_async::Ticker)s and
    /// [`Trade`](ib_async::Trade)s, and an event stream.
    pub mod ib_async {
        pub use crate::ib::{ACCOUNT_SUMMARY_TAGS, Error, IB, IbOptions, Result, StartupFetch};
        pub use crate::objects::*;
        pub use crate::order::{BracketOrder, one_cancels_all};
        pub use crate::state::{
            BarsHandle, Event, OrderKey, PnLHandle, PnLSingleHandle, RealTimeBarsHandle,
            RequestError, ScanHandle, TickerHandle, TradeHandle,
        };
        pub use crate::ticker::{Defaults, Ticker};
        pub use crate::trade::{OrderStatus, Trade, status};
        pub use ibkit_tws as tws;
        pub use ibkit_tws::types::*;
        pub use ibkit_tws::{ConnectOptions, ErrorKind, Incoming};
    }
}
