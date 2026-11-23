//! Account values, positions and P&L; see [`Client::account`].

use super::Client;
use super::route::Route;
use crate::ib::{Error, IB, Result};
use crate::state::{Collected, Event, PnLHandle, PnLSingleHandle, ReqKey, RequestError};
use chrono::NaiveTime;
use ibkit_tws::Incoming;
use ibkit_tws::consts::UNSET_DOUBLE;
use ibkit_tws::decode::PortfolioMsg;
use ibkit_tws::types::{Contract, FamilyCode};
use serde::{Deserialize, Serialize};
use tokio::sync::{broadcast, mpsc};

/// A value TWS uses for "not set": `UNSET_DOUBLE` or NaN.
fn set(v: f64) -> Option<f64> {
    (v.is_finite() && v != UNSET_DOUBLE).then_some(v)
}

/// A tag of the account summary ([`Account::summary`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AccountTag {
    AccountType,
    NetLiquidation,
    TotalCashValue,
    SettledCash,
    AccruedCash,
    BuyingPower,
    EquityWithLoanValue,
    PreviousDayEquityWithLoanValue,
    GrossPositionValue,
    RegTEquity,
    RegTMargin,
    Sma,
    InitMarginReq,
    MaintMarginReq,
    AvailableFunds,
    ExcessLiquidity,
    Cushion,
    FullInitMarginReq,
    FullMaintMarginReq,
    FullAvailableFunds,
    FullExcessLiquidity,
    LookAheadNextChange,
    LookAheadInitMarginReq,
    LookAheadMaintMarginReq,
    LookAheadAvailableFunds,
    LookAheadExcessLiquidity,
    HighestSeverity,
    DayTradesRemaining,
    DayTradesRemainingT1,
    DayTradesRemainingT2,
    DayTradesRemainingT3,
    DayTradesRemainingT4,
    Leverage,
    /// The cash ledger (cash balance, realized P&L, ...) in the base
    /// currency. TWS answers with values such as `CashBalance`, not with
    /// this tag.
    Ledger,
    /// The cash ledger in every currency of the account.
    LedgerAll,
}

impl AccountTag {
    /// Every tag except the ledgers.
    pub const STANDARD: [AccountTag; 33] = {
        use AccountTag::*;
        [
            AccountType,
            NetLiquidation,
            TotalCashValue,
            SettledCash,
            AccruedCash,
            BuyingPower,
            EquityWithLoanValue,
            PreviousDayEquityWithLoanValue,
            GrossPositionValue,
            RegTEquity,
            RegTMargin,
            Sma,
            InitMarginReq,
            MaintMarginReq,
            AvailableFunds,
            ExcessLiquidity,
            Cushion,
            FullInitMarginReq,
            FullMaintMarginReq,
            FullAvailableFunds,
            FullExcessLiquidity,
            LookAheadNextChange,
            LookAheadInitMarginReq,
            LookAheadMaintMarginReq,
            LookAheadAvailableFunds,
            LookAheadExcessLiquidity,
            HighestSeverity,
            DayTradesRemaining,
            DayTradesRemainingT1,
            DayTradesRemainingT2,
            DayTradesRemainingT3,
            DayTradesRemainingT4,
            Leverage,
        ]
    };

    pub fn as_tws(self) -> &'static str {
        match self {
            Self::AccountType => "AccountType",
            Self::NetLiquidation => "NetLiquidation",
            Self::TotalCashValue => "TotalCashValue",
            Self::SettledCash => "SettledCash",
            Self::AccruedCash => "AccruedCash",
            Self::BuyingPower => "BuyingPower",
            Self::EquityWithLoanValue => "EquityWithLoanValue",
            Self::PreviousDayEquityWithLoanValue => "PreviousDayEquityWithLoanValue",
            Self::GrossPositionValue => "GrossPositionValue",
            Self::RegTEquity => "RegTEquity",
            Self::RegTMargin => "RegTMargin",
            Self::Sma => "SMA",
            Self::InitMarginReq => "InitMarginReq",
            Self::MaintMarginReq => "MaintMarginReq",
            Self::AvailableFunds => "AvailableFunds",
            Self::ExcessLiquidity => "ExcessLiquidity",
            Self::Cushion => "Cushion",
            Self::FullInitMarginReq => "FullInitMarginReq",
            Self::FullMaintMarginReq => "FullMaintMarginReq",
            Self::FullAvailableFunds => "FullAvailableFunds",
            Self::FullExcessLiquidity => "FullExcessLiquidity",
            Self::LookAheadNextChange => "LookAheadNextChange",
            Self::LookAheadInitMarginReq => "LookAheadInitMarginReq",
            Self::LookAheadMaintMarginReq => "LookAheadMaintMarginReq",
            Self::LookAheadAvailableFunds => "LookAheadAvailableFunds",
            Self::LookAheadExcessLiquidity => "LookAheadExcessLiquidity",
            Self::HighestSeverity => "HighestSeverity",
            Self::DayTradesRemaining => "DayTradesRemaining",
            Self::DayTradesRemainingT1 => "DayTradesRemainingT+1",
            Self::DayTradesRemainingT2 => "DayTradesRemainingT+2",
            Self::DayTradesRemainingT3 => "DayTradesRemainingT+3",
            Self::DayTradesRemainingT4 => "DayTradesRemainingT+4",
            Self::Leverage => "Leverage",
            Self::Ledger => "$LEDGER",
            Self::LedgerAll => "$LEDGER:ALL",
        }
    }
}

/// One account value, as TWS sends it in the account summary and the
/// account updates.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountValue {
    pub account: String,
    /// The TWS key, such as `"NetLiquidation"` or `"CashBalance"`.
    pub tag: String,
    /// The value as TWS sends it (a number for most tags; text for
    /// `AccountType`).
    pub value: String,
    /// `value` as a number, when it is one.
    pub amount: Option<f64>,
    /// `None` for values that are not money (TWS sends no currency).
    pub currency: Option<String>,
    /// The model of [`Account::model_values`]; `None` elsewhere.
    pub model_code: Option<String>,
}

impl AccountValue {
    fn new(account: String, tag: String, value: String, currency: String, model: String) -> Self {
        AccountValue {
            account,
            tag,
            amount: value.parse().ok().and_then(set),
            value,
            currency: (!currency.is_empty()).then_some(currency),
            model_code: (!model.is_empty()).then_some(model),
        }
    }
}

/// A position in [`AccountSnapshot::portfolio`], valued at the market.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PortfolioItem {
    pub account: String,
    pub contract: Contract,
    pub quantity: f64,
    pub market_price: Option<f64>,
    pub market_value: Option<f64>,
    pub average_cost: Option<f64>,
    pub unrealized_pnl: Option<f64>,
    pub realized_pnl: Option<f64>,
}

impl From<PortfolioMsg> for PortfolioItem {
    fn from(p: PortfolioMsg) -> PortfolioItem {
        PortfolioItem {
            account: p.account,
            contract: p.contract,
            quantity: p.position,
            market_price: set(p.market_price),
            market_value: set(p.market_value),
            average_cost: set(p.average_cost),
            unrealized_pnl: set(p.unrealized_pnl),
            realized_pnl: set(p.realized_pnl),
        }
    }
}

/// The values and portfolio of one account; see [`Account::values`].
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountSnapshot {
    pub values: Vec<AccountValue>,
    pub portfolio: Vec<PortfolioItem>,
}

/// A position of an account (and model, for [`Account::model_positions`]).
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Position {
    pub account: String,
    pub model_code: Option<String>,
    pub contract: Contract,
    pub quantity: f64,
    pub avg_cost: f64,
}

/// Profit and loss of an account or of one position. A value TWS has not
/// computed is `None`.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Pnl {
    pub daily_pnl: Option<f64>,
    pub unrealized_pnl: Option<f64>,
    pub realized_pnl: Option<f64>,
    /// The position size; only for [`Account::position_pnl`].
    pub position: Option<f64>,
    /// The market value of the position; only for [`Account::position_pnl`].
    pub value: Option<f64>,
}

/// Account data; see [`Client::account`]. Every call asks TWS, so the
/// result is current.
#[derive(Clone, Copy, Debug)]
pub struct Account<'a> {
    ib: &'a IB,
}

impl Client {
    pub fn account(&self) -> Account<'_> {
        Account { ib: &self.ib }
    }
}

impl Account<'_> {
    /// `account`, or when it is empty the account of
    /// [`Connect::account`](super::Connect::account) or the only account
    /// of the login.
    fn pick(&self, account: &str) -> Result<String> {
        if !account.is_empty() {
            return Ok(account.into());
        }
        let default = &self.ib.options().account;
        if !default.is_empty() {
            return Ok(default.clone());
        }
        match self.ib.managed_accounts().as_slice() {
            [only] => Ok(only.clone()),
            accounts => Err(Error::Invalid(format!(
                "no account given and this login has {} accounts ({}); give one of them, or set the account when you connect",
                accounts.len(),
                accounts.join(", ")
            ))),
        }
    }

    /// The account summary of the accounts in `group` (`None`: `"All"`,
    /// every account of the login; or the name of an advisor group) for
    /// `tags` (empty: [`AccountTag::STANDARD`]).
    pub async fn summary(
        &self,
        group: Option<&str>,
        tags: &[AccountTag],
    ) -> Result<Vec<AccountValue>> {
        let tags = if tags.is_empty() {
            &AccountTag::STANDARD[..]
        } else {
            tags
        };
        let tags: Vec<&str> = tags.iter().map(|t| t.as_tws()).collect();
        let group = group.unwrap_or("All");
        let c = self.ib.client();
        let req_id = c.next_req_id();
        let items = self
            .ib
            .request("reqAccountSummary", ReqKey::Id(req_id), None, |c| {
                c.req_account_summary(req_id, group, &tags.join(","))
            })
            .await;
        // TWS keeps the subscription open after the End message.
        if let Err(e) = c.cancel_account_summary(req_id) {
            tracing::debug!(error = %e, "cancelling the account summary failed");
        }
        Ok(items?
            .into_iter()
            .filter_map(|item| match item {
                Collected::Msg(Incoming::AccountSummary {
                    account,
                    tag,
                    value,
                    currency,
                    ..
                }) => Some(AccountValue::new(
                    account,
                    tag,
                    value,
                    currency,
                    String::new(),
                )),
                _ => None,
            })
            .collect())
    }

    /// The values and the portfolio of `account` (empty: see
    /// [`Connect::account`](super::Connect::account)).
    ///
    /// TWS sends account updates for one account per connection, so this
    /// ends the account updates that a `compat()` caller subscribed.
    pub async fn values(&self, account: &str) -> Result<AccountSnapshot> {
        let account = self.pick(account)?;
        if self.ib.state().account_updates_open {
            return Err(Error::Invalid(
                "the account values were asked while an account update stream is open, but TWS has one account update subscription per connection and this call would end it; read the values of the open stream (latest), or close the stream first".into(),
            ));
        }
        let items = self
            .ib
            .request("reqAccountUpdates", ReqKey::AccountValues, None, |c| {
                c.req_account_updates(true, &account)
            })
            .await;
        if let Err(e) = self.ib.client().req_account_updates(false, &account) {
            tracing::debug!(error = %e, "cancelling the account updates failed");
        }
        let mut snapshot = AccountSnapshot {
            values: Vec::new(),
            portfolio: Vec::new(),
        };
        for item in items? {
            match item {
                Collected::Msg(Incoming::UpdateAccountValue {
                    key,
                    value,
                    currency,
                    account: a,
                }) if a == account => {
                    snapshot
                        .values
                        .push(AccountValue::new(a, key, value, currency, String::new()))
                }
                Collected::Msg(Incoming::UpdatePortfolio(p)) if p.account == account => {
                    snapshot.portfolio.push(PortfolioItem::from(*p))
                }
                _ => {}
            }
        }
        Ok(snapshot)
    }

    /// The values of `account` in `model_code` (an advisor model; empty for
    /// none). An empty `account` with a model gives the model's values of
    /// every account. `ledger_and_nlv` asks only for the net liquidation
    /// value and the cash ledger (TWS's `ledgerAndNLV`).
    pub async fn model_values(
        &self,
        account: &str,
        model_code: &str,
        ledger_and_nlv: bool,
    ) -> Result<Vec<AccountValue>> {
        let c = self.ib.client();
        let req_id = c.next_req_id();
        let items = self
            .ib
            .request("reqAccountUpdatesMulti", ReqKey::Id(req_id), None, |c| {
                c.req_account_updates_multi(req_id, account, model_code, ledger_and_nlv)
            })
            .await;
        if let Err(e) = c.cancel_account_updates_multi(req_id) {
            tracing::debug!(error = %e, "cancelling the account updates failed");
        }
        Ok(items?
            .into_iter()
            .filter_map(|item| match item {
                Collected::Msg(Incoming::AccountUpdateMulti {
                    account,
                    model_code,
                    key,
                    value,
                    currency,
                    ..
                }) => Some(AccountValue::new(account, key, value, currency, model_code)),
                _ => None,
            })
            .collect())
    }

    /// The positions of every account of the login.
    ///
    /// TWS has one position subscription per connection, so this ends the
    /// position updates that a `compat()` caller subscribed.
    pub async fn positions(&self) -> Result<Vec<Position>> {
        if self.ib.state().positions_open {
            return Err(Error::Invalid(
                "the positions were asked while a position stream is open, but TWS has one position subscription per connection and this call would end it; read the positions of the open stream (latest), or close the stream first".into(),
            ));
        }
        let positions = self.ib.req_positions().await;
        if let Err(e) = self.ib.client().cancel_positions() {
            tracing::debug!(error = %e, "cancelling the positions failed");
        }
        Ok(positions?
            .into_iter()
            .map(|p| Position {
                account: p.account,
                model_code: None,
                contract: p.contract,
                quantity: p.position,
                avg_cost: p.avg_cost,
            })
            .collect())
    }

    /// The positions of `account` in `model_code` (an advisor model; empty
    /// for none). An empty `account` with a model gives the model's
    /// positions in every account.
    pub async fn model_positions(&self, account: &str, model_code: &str) -> Result<Vec<Position>> {
        let c = self.ib.client();
        let req_id = c.next_req_id();
        let items = self
            .ib
            .request("reqPositionsMulti", ReqKey::Id(req_id), None, |c| {
                c.req_positions_multi(req_id, account, model_code)
            })
            .await;
        if let Err(e) = c.cancel_positions_multi(req_id) {
            tracing::debug!(error = %e, "cancelling the positions failed");
        }
        Ok(items?
            .into_iter()
            .filter_map(|item| match item {
                Collected::Msg(Incoming::PositionMulti {
                    account,
                    model_code,
                    contract,
                    position,
                    avg_cost,
                    ..
                }) => Some(Position {
                    account,
                    model_code: (!model_code.is_empty()).then_some(model_code),
                    contract: *contract,
                    quantity: position,
                    avg_cost,
                }),
                _ => None,
            })
            .collect())
    }

    /// Stream the P&L of `account` (empty: see
    /// [`Connect::account`](super::Connect::account)) in `model_code`
    /// (empty for none). TWS sends it about once a second. Dropping the
    /// stream cancels it.
    pub fn pnl(&self, account: &str, model_code: &str) -> Result<PnlStream> {
        let account = self.pick(account)?;
        let events = self.ib.events();
        let (req_id, handle) = self.ib.subscribe_pnl(&account, model_code)?;
        Ok(PnlStream {
            ib: self.ib.clone(),
            req_id,
            account,
            model_code: model_code.into(),
            of: PnlOf::Account(handle),
            events,
            open: true,
        })
    }

    /// Stream the P&L of the position in contract `con_id` of `account`
    /// (empty: see [`Connect::account`](super::Connect::account)) in
    /// `model_code` (empty for none). Dropping the stream cancels it.
    pub fn position_pnl(&self, account: &str, model_code: &str, con_id: i32) -> Result<PnlStream> {
        let account = self.pick(account)?;
        let events = self.ib.events();
        let (req_id, handle) = self.ib.subscribe_pnl_single(&account, model_code, con_id)?;
        Ok(PnlStream {
            ib: self.ib.clone(),
            req_id,
            account,
            model_code: model_code.into(),
            of: PnlOf::Position(con_id, handle),
            events,
            open: true,
        })
    }

    /// The family code of each account of the login.
    pub async fn family_codes(&self) -> Result<Vec<FamilyCode>> {
        self.ib.req_family_codes().await
    }

    /// Stream the account summary of [`Account::summary`]: the values now,
    /// then each value that changes (TWS sends changes about every three
    /// minutes). TWS allows two summary subscriptions at a time. Dropping
    /// the stream cancels it.
    pub fn summary_stream(
        &self,
        group: Option<&str>,
        tags: &[AccountTag],
    ) -> Result<AccountValueStream> {
        let tags = if tags.is_empty() {
            &AccountTag::STANDARD[..]
        } else {
            tags
        };
        let tags = tags
            .iter()
            .map(|t| t.as_tws())
            .collect::<Vec<_>>()
            .join(",");
        let group = group.unwrap_or("All").to_string();
        let route = Route::open(
            self.ib,
            move |c, id| c.req_account_summary(id, &group, &tags),
            Some(Box::new(|c, id| c.cancel_account_summary(id))),
        )?;
        Ok(AccountValueStream { route })
    }

    /// Stream the values of [`Account::model_values`]: the values now, then
    /// each value that changes. Dropping the stream cancels it.
    pub fn model_values_stream(
        &self,
        account: &str,
        model_code: &str,
        ledger_and_nlv: bool,
    ) -> Result<AccountValueStream> {
        let (account, model_code) = (account.to_string(), model_code.to_string());
        let route = Route::open(
            self.ib,
            move |c, id| c.req_account_updates_multi(id, &account, &model_code, ledger_and_nlv),
            Some(Box::new(|c, id| c.cancel_account_updates_multi(id))),
        )?;
        Ok(AccountValueStream { route })
    }

    /// Stream the values and the portfolio of `account` (empty: see
    /// [`Connect::account`](super::Connect::account)): the values now, then
    /// each change (TWS sends changes about every three minutes, and a
    /// position at once when it changes). Dropping the stream cancels it.
    ///
    /// TWS has one account update subscription per connection: a second
    /// stream, or [`Account::values`] while this one is open, fails.
    pub fn updates(&self, account: &str) -> Result<AccountUpdateStream> {
        let account = self.pick(account)?;
        {
            let mut state = self.ib.state();
            if state.account_updates_open || state.pending.contains_key(&ReqKey::AccountValues) {
                return Err(Error::Invalid(
                    "an account update stream (or an account values call) is already open on this connection, and TWS has one account update subscription per connection; read that stream, or close it before you open a new one".into(),
                ));
            }
            state.account_updates_open = true;
        }
        // Tap before the request, so no update is missed. On a send error,
        // dropping the stream clears the open flag.
        let stream = AccountUpdateStream {
            ib: self.ib.clone(),
            messages: self.ib.tap(|m| {
                matches!(
                    m,
                    Incoming::UpdateAccountValue { .. }
                        | Incoming::UpdatePortfolio(_)
                        | Incoming::UpdateAccountTime { .. }
                )
            }),
            account,
            open: true,
        };
        self.ib
            .client()
            .req_account_updates(true, &stream.account)?;
        Ok(stream)
    }

    /// Stream the positions of every account of the login: the positions
    /// now, then each one that changes. Dropping the stream cancels it.
    ///
    /// TWS has one position subscription per connection: a second stream,
    /// or [`Account::positions`] while this one is open, fails.
    pub fn positions_stream(&self) -> Result<PositionStream> {
        {
            let mut state = self.ib.state();
            if state.positions_open || state.pending.contains_key(&ReqKey::Positions) {
                return Err(Error::Invalid(
                    "a position stream (or a positions call) is already open on this connection, and TWS has one position subscription per connection; read that stream, or close it before you open a new one".into(),
                ));
            }
            state.positions_open = true;
        }
        let stream = PositionStream {
            ib: self.ib.clone(),
            messages: self.ib.tap(|m| matches!(m, Incoming::Position { .. })),
            open: true,
        };
        self.ib.client().req_positions()?;
        Ok(stream)
    }

    /// Stream the positions of [`Account::model_positions`]: the positions
    /// now, then each one that changes. Dropping the stream cancels it.
    pub fn model_positions_stream(
        &self,
        account: &str,
        model_code: &str,
    ) -> Result<ModelPositionStream> {
        let (account, model_code) = (account.to_string(), model_code.to_string());
        let route = Route::open(
            self.ib,
            move |c, id| c.req_positions_multi(id, &account, &model_code),
            Some(Box::new(|c, id| c.cancel_positions_multi(id))),
        )?;
        Ok(ModelPositionStream { route })
    }
}

/// Account values as TWS sends them; see [`Account::summary_stream`] and
/// [`Account::model_values_stream`].
#[derive(Debug)]
pub struct AccountValueStream {
    route: Route,
}

impl AccountValueStream {
    /// The next value. `None` after [`AccountValueStream::close`]; an
    /// error when TWS refuses the subscription or the connection closes.
    /// The stream ends after an error.
    pub async fn next(&mut self) -> Option<Result<AccountValue>> {
        loop {
            return Some(match self.route.next("the account value stream").await? {
                Ok(Incoming::AccountSummary {
                    account,
                    tag,
                    value,
                    currency,
                    ..
                }) => Ok(AccountValue::new(
                    account,
                    tag,
                    value,
                    currency,
                    String::new(),
                )),
                Ok(Incoming::AccountUpdateMulti {
                    account,
                    model_code,
                    key,
                    value,
                    currency,
                    ..
                }) => Ok(AccountValue::new(account, key, value, currency, model_code)),
                Ok(_) => continue,
                Err(e) => Err(e),
            });
        }
    }

    /// Cancel the subscription. Dropping the stream does the same.
    pub fn close(&mut self) {
        self.route.close();
    }
}

/// A change to the account of an [`AccountUpdateStream`].
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", tag = "type")]
pub enum AccountUpdate {
    Value {
        value: AccountValue,
    },
    Portfolio {
        item: Box<PortfolioItem>,
    },
    /// The time of the account's last update, in the time zone of TWS.
    Time {
        time: NaiveTime,
    },
}

/// See [`Account::updates`].
#[derive(Debug)]
pub struct AccountUpdateStream {
    ib: IB,
    messages: mpsc::UnboundedReceiver<Incoming>,
    account: String,
    open: bool,
}

impl AccountUpdateStream {
    /// The values and the portfolio of the account now, without waiting.
    pub fn latest(&self) -> AccountSnapshot {
        let values = self
            .ib
            .account_values(&self.account)
            .into_iter()
            .filter(|v| v.model_code.is_empty())
            .map(|v| AccountValue::new(v.account, v.tag, v.value, v.currency, v.model_code))
            .collect();
        let portfolio = self
            .ib
            .portfolio(&self.account)
            .into_iter()
            .map(|p| PortfolioItem {
                account: p.account,
                contract: p.contract,
                quantity: p.position,
                market_price: set(p.market_price),
                market_value: set(p.market_value),
                average_cost: set(p.average_cost),
                unrealized_pnl: set(p.unrealized_pnl),
                realized_pnl: set(p.realized_pnl),
            })
            .collect();
        AccountSnapshot { values, portfolio }
    }

    /// The next change. `None` after [`AccountUpdateStream::close`]; an
    /// error when the connection closes, which ends the stream.
    pub async fn next(&mut self) -> Option<Result<AccountUpdate>> {
        while self.open {
            let update = match self.messages.recv().await {
                Some(Incoming::UpdateAccountValue {
                    key,
                    value,
                    currency,
                    account,
                }) if account == self.account => AccountUpdate::Value {
                    value: AccountValue::new(account, key, value, currency, String::new()),
                },
                Some(Incoming::UpdatePortfolio(p)) if p.account == self.account => {
                    AccountUpdate::Portfolio {
                        item: Box::new(PortfolioItem::from(*p)),
                    }
                }
                Some(Incoming::UpdateAccountTime {
                    timestamp: time_stamp,
                }) => match NaiveTime::parse_from_str(&time_stamp, "%H:%M") {
                    Ok(time) => AccountUpdate::Time { time },
                    Err(_) => {
                        tracing::warn!(time_stamp, "TWS sent an account time that is not HH:mm");
                        continue;
                    }
                },
                Some(_) => continue,
                None => {
                    self.close();
                    return Some(Err(Error::Disconnected("the account update stream")));
                }
            };
            return Some(Ok(update));
        }
        None
    }

    /// Cancel the subscription. Dropping the stream does the same.
    pub fn close(&mut self) {
        if std::mem::take(&mut self.open) {
            self.messages.close();
            self.ib.state().account_updates_open = false;
            if self.ib.is_connected()
                && let Err(e) = self.ib.client().req_account_updates(false, &self.account)
            {
                tracing::warn!(error = %e, "cancelling the account update stream failed");
            }
        }
    }
}

impl Drop for AccountUpdateStream {
    fn drop(&mut self) {
        self.close();
    }
}

/// See [`Account::positions_stream`].
#[derive(Debug)]
pub struct PositionStream {
    ib: IB,
    messages: mpsc::UnboundedReceiver<Incoming>,
    open: bool,
}

impl PositionStream {
    /// The positions of every account now, without waiting. A closed
    /// position (quantity 0) is left out.
    pub fn latest(&self) -> Vec<Position> {
        self.ib
            .positions("")
            .into_iter()
            .map(|p| Position {
                account: p.account,
                model_code: None,
                contract: p.contract,
                quantity: p.position,
                avg_cost: p.avg_cost,
            })
            .collect()
    }

    /// The next position, also one that closed (quantity 0). `None` after
    /// [`PositionStream::close`]; an error when the connection closes,
    /// which ends the stream.
    pub async fn next(&mut self) -> Option<Result<Position>> {
        while self.open {
            match self.messages.recv().await {
                Some(Incoming::Position {
                    account,
                    contract,
                    position,
                    avg_cost,
                }) => {
                    return Some(Ok(Position {
                        account,
                        model_code: None,
                        contract: *contract,
                        quantity: position,
                        avg_cost,
                    }));
                }
                Some(_) => {}
                None => {
                    self.close();
                    return Some(Err(Error::Disconnected("the position stream")));
                }
            }
        }
        None
    }

    /// Cancel the subscription. Dropping the stream does the same.
    pub fn close(&mut self) {
        if std::mem::take(&mut self.open) {
            self.messages.close();
            self.ib.state().positions_open = false;
            if self.ib.is_connected()
                && let Err(e) = self.ib.client().cancel_positions()
            {
                tracing::warn!(error = %e, "cancelling the position stream failed");
            }
        }
    }
}

impl Drop for PositionStream {
    fn drop(&mut self) {
        self.close();
    }
}

/// See [`Account::model_positions_stream`].
#[derive(Debug)]
pub struct ModelPositionStream {
    route: Route,
}

impl ModelPositionStream {
    /// The next position, also one that closed (quantity 0). `None` after
    /// [`ModelPositionStream::close`]; an error when TWS refuses the
    /// subscription or the connection closes. The stream ends after an
    /// error.
    pub async fn next(&mut self) -> Option<Result<Position>> {
        loop {
            return Some(match self.route.next("the model position stream").await? {
                Ok(Incoming::PositionMulti {
                    account,
                    model_code,
                    contract,
                    position,
                    avg_cost,
                    ..
                }) => Ok(Position {
                    account,
                    model_code: (!model_code.is_empty()).then_some(model_code),
                    contract: *contract,
                    quantity: position,
                    avg_cost,
                }),
                Ok(_) => continue,
                Err(e) => Err(e),
            });
        }
    }

    /// Cancel the subscription. Dropping the stream does the same.
    pub fn close(&mut self) {
        self.route.close();
    }
}

#[derive(Debug)]
enum PnlOf {
    Account(PnLHandle),
    /// The conId and its P&L.
    Position(i32, PnLSingleHandle),
}

/// P&L updates of an account or a position; see [`Account::pnl`] and
/// [`Account::position_pnl`].
#[derive(Debug)]
pub struct PnlStream {
    ib: IB,
    req_id: i32,
    account: String,
    model_code: String,
    of: PnlOf,
    events: broadcast::Receiver<Event>,
    open: bool,
}

impl PnlStream {
    /// The P&L now, without waiting.
    pub fn latest(&self) -> Pnl {
        match &self.of {
            PnlOf::Account(h) => {
                let p = h.read();
                Pnl {
                    daily_pnl: set(p.daily_pnl),
                    unrealized_pnl: set(p.unrealized_pnl),
                    realized_pnl: set(p.realized_pnl),
                    position: None,
                    value: None,
                }
            }
            PnlOf::Position(_, h) => {
                let p = h.read();
                Pnl {
                    daily_pnl: set(p.daily_pnl),
                    unrealized_pnl: set(p.unrealized_pnl),
                    realized_pnl: set(p.realized_pnl),
                    position: set(p.position),
                    value: set(p.value),
                }
            }
        }
    }

    /// The P&L after its next update. `None` after [`PnlStream::close`]; an
    /// error when TWS refuses the subscription or the connection closes.
    /// The stream ends after an error.
    pub async fn next(&mut self) -> Option<Result<Pnl>> {
        while self.open {
            match self.events.recv().await {
                // The engine has one subscription per account, model and
                // conId, so these identify this stream's updates.
                Ok(Event::PnL(p))
                    if matches!(self.of, PnlOf::Account(_))
                        && (p.account == self.account && p.model_code == self.model_code) =>
                {
                    return Some(Ok(self.latest()));
                }
                Ok(Event::PnLSingle(p))
                    if matches!(self.of, PnlOf::Position(con_id, _) if con_id == p.con_id)
                        && (p.account == self.account && p.model_code == self.model_code) =>
                {
                    return Some(Ok(self.latest()));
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
                    return Some(Err(Error::Disconnected("the P&L stream")));
                }
                Err(broadcast::error::RecvError::Lagged(_)) => return Some(Ok(self.latest())),
                Ok(_) => {}
            }
        }
        None
    }

    /// Cancel the subscription. Dropping the stream does the same.
    pub fn close(&mut self) {
        if !std::mem::take(&mut self.open) || !self.ib.is_connected() {
            return;
        }
        let r = match self.of {
            PnlOf::Account(_) => self.ib.cancel_pnl(&self.account, &self.model_code),
            PnlOf::Position(con_id, _) => {
                self.ib
                    .cancel_pnl_single(&self.account, &self.model_code, con_id)
            }
        };
        if let Err(e) = r {
            tracing::warn!(error = %e, "cancelling the P&L stream failed");
        }
    }
}

impl Drop for PnlStream {
    fn drop(&mut self) {
        self.close();
    }
}
