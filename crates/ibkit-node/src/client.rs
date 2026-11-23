//! The ibkit client API (`ibkit::Client`) for the root `@ibkit/node` export.
//! Every request is async. Values cross as JSON in the core's camelCase
//! serde form; `ts/wire.ts` turns them into the public types. Requests that
//! return data go through `request` (async) and `call` (sync); requests that
//! return a handle (a stream, a trade) have their own method.

use crate::stream::{Source, Stream, source, stream_class};
use crate::{err, from_json, invalid, to_json};
use chrono::{DateTime, Utc};
use ibkit::{
    AccountTag, AccountUpdateStream, AccountValueStream, AdvisorData, BarSize, BarStream,
    BarStreamOptions, BulletinStream, CancelOptions, Client, ConfigUpdate, Contract, DepthOptions,
    DepthStream, DisplayGroupContract, DisplayGroupHandle, DisplayGroupStream, ExecutionFilter,
    ExerciseAction, ExerciseOptions, LogLevel, MarketData, ModelPositionStream, NewsTickStream,
    Order, OrderBoundStream, Period, PnlStream, PositionStream, QuoteOptions, QuoteStream,
    RealTimeBarOptions, ScanStream, ScannerSubscription, SnapshotOptions, TickKind, TickOptions,
    TickStream, Trade, TradeUpdates, VerifyAnswer, VerifyChallenge, WhatToShow, WshFilter,
    tws::types::TagValue,
};
use napi::threadsafe_function::{ThreadSafeCallContext, ThreadsafeFunction};
use napi::{Env, JsFunction, JsObject, Result};
use napi_derive::napi;
use serde::Deserialize;
use serde_json::Value;
use std::time::Duration;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ConnectArgs {
    host: String,
    port: u16,
    client_id: i32,
    /// Seconds.
    timeout: f64,
    /// Seconds; `null` waits forever.
    request_timeout: Option<f64>,
    readonly: bool,
    account: String,
    market_data: MarketData,
    connect_options: String,
    optional_capabilities: String,
    verify: Option<VerifyArgs>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct VerifyArgs {
    api_name: String,
    api_version: String,
    opaque_isv_key: Option<String>,
}

pub(crate) fn seconds(value: f64, option: &str) -> Result<Duration> {
    Duration::try_from_secs_f64(value).ok().filter(|d| !d.is_zero()).ok_or_else(|| {
        invalid(format!(
            "{option} is {value}; give a number of seconds above 0, for example 4 (or null for requestTimeout to wait forever)"
        ))
    })
}

/// Connect to TWS or IB Gateway (`ibkit::Client::connect`). `sign` answers
/// the vendor verification challenge of `args.verify`; it is called as
/// `sign(null, challenge)` and returns the answer.
#[napi(ts_return_type = "Promise<ConnectionCore>")]
pub fn connect(env: Env, args: Value, sign: Option<JsFunction>) -> Result<JsObject> {
    let a: ConnectArgs = from_json(args, "The connect options")?;
    let request_timeout = match a.request_timeout {
        Some(t) => Some(seconds(t, "requestTimeout")?),
        None => None,
    };
    let mut connect = ibkit::Connect::new(&a.host, a.port)
        .client_id(a.client_id)
        .timeout(seconds(a.timeout, "timeout")?)
        .request_timeout(request_timeout)
        .readonly(a.readonly)
        .account(&a.account)
        .market_data(a.market_data)
        .connect_options(&a.connect_options)
        .optional_capabilities(&a.optional_capabilities);
    if let Some(v) = a.verify {
        let sign = sign.ok_or_else(|| {
            invalid("verify has no sign function; pass verify: { apiName, apiVersion, sign(challenge) { return { apiData } } }")
        })?;
        let mut signer: ThreadsafeFunction<Value> =
            env.create_threadsafe_function(&sign, 0, |ctx: ThreadSafeCallContext<Value>| {
                Ok(vec![ctx.value])
            })?;
        // The client keeps the signer for its life; it must not keep Node running.
        signer.unref(&env)?;
        connect = connect.verify(
            &v.api_name,
            &v.api_version,
            v.opaque_isv_key.as_deref(),
            move |challenge: &VerifyChallenge| {
                let asked = to_json(challenge).map_err(|e| e.reason)?;
                // The core asks on a runtime thread and needs the answer
                // before it goes on; the JavaScript thread waits for connect.
                let answer = tokio::task::block_in_place(|| {
                    napi::bindgen_prelude::block_on(signer.call_async::<Value>(Ok(asked)))
                });
                answer
                    .and_then(|a| from_json::<VerifyAnswer>(a, "The answer of verify.sign"))
                    .map_err(|e| {
                        format!(
                            "verify.sign failed: {}. It must return {{ apiData, xyzResponse }} at once (not a Promise), with xyzResponse when the challenge has an xyzChallenge",
                            e.reason
                        )
                    })
            },
        );
    }
    env.execute_tokio_future(async move { connect.await.map_err(err) }, |_, client| {
        Ok(ConnectionCore { client })
    })
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct BarsArgs {
    what_to_show: WhatToShow,
    end: Option<DateTime<Utc>>,
    use_rth: bool,
    options: Vec<TagValue>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct TicksArgs {
    start: Option<DateTime<Utc>>,
    end: Option<DateTime<Utc>>,
    count: Option<u32>,
    use_rth: bool,
    ignore_size: bool,
    options: Vec<TagValue>,
}

/// A connection (`ibkit::Client`).
#[napi]
pub struct ConnectionCore {
    client: Client,
}

#[napi]
impl ConnectionCore {
    #[napi]
    pub fn is_connected(&self) -> bool {
        self.client.is_connected()
    }
    /// Disconnect after the queued requests are sent.
    #[napi]
    pub async fn close(&self) {
        self.client.close().await;
    }
    #[napi]
    pub fn accounts(&self) -> Vec<String> {
        self.client.accounts()
    }
    #[napi]
    pub fn server_version(&self) -> i32 {
        self.client.server_version()
    }

    /// A request that answers with data, by the camelCase name of its Rust
    /// method (namespaced where two namespaces share one).
    #[napi]
    pub async fn request(&self, method: String, args: Vec<Value>) -> Result<Value> {
        let ib = &self.client;
        dispatch!(method, args, "The client", {
            "serverTime" => | | ib.server_time().await.map_err(err)?,
            "userInfo" => | | ib.user_info().await.map_err(err)?,
            "config" => | | ib.config().await.map_err(err)?,
            "updateConfig" => |update: ConfigUpdate| ib.update_config(&update).await.map_err(err)?,

            "resolve" => |contract: Contract| ib.contracts().resolve(&contract).await.map_err(err)?,
            "stock" => |symbol: String| ib.contracts().stock(&symbol).await.map_err(err)?,
            "details" => |contract: Contract| ib.contracts().details(&contract).await.map_err(err)?,
            "search" => |pattern: String| ib.contracts().search(&pattern).await.map_err(err)?,
            "optionChains" => |underlying: Contract, exchange: Option<String>|
                ib.contracts().option_chains(&underlying, exchange.as_deref()).await.map_err(err)?,
            "marketRule" => |rule_id: i32| ib.contracts().market_rule(rule_id).await.map_err(err)?,
            "smartComponents" => |bbo_exchange: String| ib.contracts().smart_components(&bbo_exchange).await.map_err(err)?,

            "quote" => |contract: Contract| ib.market().quote(&contract).await.map_err(err)?,
            "quoteWith" => |contract: Contract, options: SnapshotOptions| ib.market().quote_with(&contract, &options).await.map_err(err)?,
            "depthExchanges" => | | ib.market().depth_exchanges().await.map_err(err)?,
            "impliedVolatility" => |option: Contract, option_price: f64, underlying_price: f64, options: Vec<TagValue>|
                ib.market().implied_volatility(&option, option_price, underlying_price, &options).await.map_err(err)?,
            "optionPrice" => |option: Contract, volatility: f64, underlying_price: f64, options: Vec<TagValue>|
                ib.market().option_price(&option, volatility, underlying_price, &options).await.map_err(err)?,

            "history.bars" => |contract: Contract, period: Period, bar_size: BarSize, o: BarsArgs|
                ib.history().bars(&contract, period, bar_size).what_to_show(o.what_to_show).end(o.end).use_rth(o.use_rth).options(o.options).await.map_err(err)?,
            "history.schedule" => |contract: Contract, period: Period, o: BarsArgs|
                ib.history().schedule(&contract, period).end(o.end).use_rth(o.use_rth).await.map_err(err)?,
            "history.ticks" => |contract: Contract, what_to_show: WhatToShow, o: TicksArgs| {
                let request = ib.history().ticks(&contract, what_to_show).start(o.start).end(o.end).use_rth(o.use_rth).ignore_size(o.ignore_size).options(o.options);
                match o.count {
                    Some(count) => request.count(count),
                    None => request,
                }
                .await
                .map_err(err)?
            },
            "earliest" => |contract: Contract, what_to_show: WhatToShow, use_rth: bool|
                ib.history().earliest(&contract, what_to_show, use_rth).await.map_err(err)?,
            "histogram" => |contract: Contract, period: Period, use_rth: bool|
                ib.history().histogram(&contract, period, use_rth).await.map_err(err)?,

            "completed" => |api_only: bool| ib.orders().completed(api_only).await.map_err(err)?,
            "executions" => |filter: ExecutionFilter| ib.orders().executions(&filter).await.map_err(err)?,
            "softDollarTiers" => | | ib.orders().soft_dollar_tiers().await.map_err(err)?,
            "preview" => |contract: Contract, order: Order| ib.orders().preview(&contract, &order).await.map_err(err)?,

            "summary" => |group: Option<String>, tags: Vec<AccountTag>|
                ib.account().summary(group.as_deref(), &tags).await.map_err(err)?,
            "values" => |account: String| ib.account().values(&account).await.map_err(err)?,
            "modelValues" => |account: String, model_code: String, ledger_and_nlv: bool|
                ib.account().model_values(&account, &model_code, ledger_and_nlv).await.map_err(err)?,
            "positions" => | | ib.account().positions().await.map_err(err)?,
            "modelPositions" => |account: String, model_code: String| ib.account().model_positions(&account, &model_code).await.map_err(err)?,
            "familyCodes" => | | ib.account().family_codes().await.map_err(err)?,

            "advisor.read" => |data: AdvisorData| ib.advisor().read(data).await.map_err(err)?,
            "advisor.replace" => |data: AdvisorData, xml: String| ib.advisor().replace(data, &xml).await.map_err(err)?,
            "parameters" => | | ib.scanner().parameters().await.map_err(err)?,
            "scan" => |subscription: ScannerSubscription| ib.scanner().scan(&subscription).await.map_err(err)?,
            "providers" => | | ib.news().providers().await.map_err(err)?,
            "article" => |provider: String, article_id: String, options: Vec<TagValue>|
                ib.news().article(&provider, &article_id, &options).await.map_err(err)?,
            "headlines" => |con_id: i32, providers: Vec<String>, start: Option<DateTime<Utc>>, end: Option<DateTime<Utc>>, max: i32, options: Vec<TagValue>| {
                let providers: Vec<&str> = providers.iter().map(String::as_str).collect();
                ib.news().headlines(con_id, &providers, start, end, max, &options).await.map_err(err)?
            },
            "meta" => | | ib.wsh().meta().await.map_err(err)?,
            "events" => |filter: WshFilter| ib.wsh().events(&filter).await.map_err(err)?,
            "displayGroups.list" => | | ib.display_groups().list().await.map_err(err)?,
        })
    }

    /// A request that answers at once, as `request` names them.
    #[napi]
    pub fn call(&self, method: String, args: Vec<Value>) -> Result<Value> {
        let ib = &self.client;
        dispatch!(method, args, "The client", {
            "setLogLevel" => |level: LogLevel| ib.set_log_level(level).map_err(err)?,
            "setData" => |market_data: MarketData| ib.market().set_data(market_data).map_err(err)?,
            "cancelAll" => | | ib.orders().cancel_all().map_err(err)?,
            "cancelAllWith" => |options: CancelOptions| ib.orders().cancel_all_with(&options).map_err(err)?,
            "bindManualOrders" => |bind: bool| ib.orders().bind_manual_orders(bind).map_err(err)?,
            "exercise" => |contract: Contract, action: ExerciseAction, quantity: i32, options: ExerciseOptions|
                ib.orders().exercise(&contract, action, quantity, &options).map_err(err)?,
        })
    }

    #[napi]
    pub fn stream(&self, contract: Value, options: Value) -> Result<QuoteStreamCore> {
        let contract: Contract = from_json(contract, "The contract")?;
        let options: QuoteOptions = from_json(options, "The quote options")?;
        let stream = self.client.market().stream_with(&contract, &options);
        Ok(QuoteStreamCore(Stream::new(stream.map_err(err)?)))
    }

    #[napi]
    pub fn depth(&self, contract: Value, options: Value) -> Result<DepthStreamCore> {
        let contract: Contract = from_json(contract, "The contract")?;
        let options: DepthOptions = from_json(options, "The depth options")?;
        let stream = self.client.market().depth(&contract, &options);
        Ok(DepthStreamCore(Stream::new(stream.map_err(err)?)))
    }

    #[napi]
    pub fn ticks(&self, contract: Value, kind: Value, options: Value) -> Result<TickStreamCore> {
        let contract: Contract = from_json(contract, "The contract")?;
        let kind: TickKind = from_json(kind, "The tick kind")?;
        let options: TickOptions = from_json(options, "The tick options")?;
        let stream = self.client.market().ticks(&contract, kind, &options);
        Ok(TickStreamCore(Stream::new(stream.map_err(err)?)))
    }

    /// Five-second bars (`Market::bars`).
    #[napi]
    pub fn bars(&self, contract: Value, options: Value) -> Result<BarStreamCore> {
        let contract: Contract = from_json(contract, "The contract")?;
        let options: RealTimeBarOptions = from_json(options, "The bar options")?;
        let stream = self.client.market().bars(&contract, &options);
        Ok(BarStreamCore(Stream::new(stream.map_err(err)?)))
    }

    /// Historical bars kept up to date (`History::stream`).
    #[napi]
    pub fn history_stream(
        &self,
        contract: Value,
        period: Value,
        bar_size: Value,
        options: Value,
    ) -> Result<BarStreamCore> {
        let contract: Contract = from_json(contract, "The contract")?;
        let period: Period = from_json(period, "The period")?;
        let bar_size: BarSize = from_json(bar_size, "The bar size")?;
        let options: BarStreamOptions = from_json(options, "The bar stream options")?;
        let stream = self
            .client
            .history()
            .stream(&contract, period, bar_size, &options);
        Ok(BarStreamCore(Stream::new(stream.map_err(err)?)))
    }

    #[napi]
    pub fn pnl(&self, account: String, model_code: String) -> Result<PnlStreamCore> {
        let stream = self.client.account().pnl(&account, &model_code);
        Ok(PnlStreamCore(Stream::new(stream.map_err(err)?)))
    }

    #[napi]
    pub fn position_pnl(
        &self,
        account: String,
        model_code: String,
        con_id: i32,
    ) -> Result<PnlStreamCore> {
        let stream = self
            .client
            .account()
            .position_pnl(&account, &model_code, con_id);
        Ok(PnlStreamCore(Stream::new(stream.map_err(err)?)))
    }

    #[napi]
    pub fn scan_stream(&self, subscription: Value) -> Result<ScanStreamCore> {
        let subscription: ScannerSubscription =
            from_json(subscription, "The scanner subscription")?;
        let stream = self.client.scanner().stream(&subscription);
        Ok(ScanStreamCore(Stream::new(stream.map_err(err)?)))
    }

    /// The account summary of `group` (`null`: all accounts) and its updates
    /// (`Account::summary_stream`).
    #[napi]
    pub fn summary_stream(
        &self,
        group: Option<String>,
        tags: Value,
    ) -> Result<AccountValueStreamCore> {
        let tags: Vec<AccountTag> = from_json(tags, "The account tags")?;
        let stream = self
            .client
            .account()
            .summary_stream(group.as_deref(), &tags);
        Ok(AccountValueStreamCore(Stream::new(stream.map_err(err)?)))
    }

    #[napi]
    pub fn model_values_stream(
        &self,
        account: String,
        model_code: String,
        ledger_and_nlv: bool,
    ) -> Result<AccountValueStreamCore> {
        let stream =
            self.client
                .account()
                .model_values_stream(&account, &model_code, ledger_and_nlv);
        Ok(AccountValueStreamCore(Stream::new(stream.map_err(err)?)))
    }

    /// The values, portfolio and time of `account` as they change
    /// (`Account::updates`).
    #[napi]
    pub fn account_updates(&self, account: String) -> Result<AccountUpdateStreamCore> {
        let stream = self.client.account().updates(&account);
        Ok(AccountUpdateStreamCore(Stream::new(stream.map_err(err)?)))
    }

    #[napi]
    pub fn positions_stream(&self) -> Result<PositionStreamCore> {
        let stream = self.client.account().positions_stream();
        Ok(PositionStreamCore(Stream::new(stream.map_err(err)?)))
    }

    #[napi]
    pub fn model_positions_stream(
        &self,
        account: String,
        model_code: String,
    ) -> Result<ModelPositionStreamCore> {
        let stream = self
            .client
            .account()
            .model_positions_stream(&account, &model_code);
        Ok(ModelPositionStreamCore(Stream::new(stream.map_err(err)?)))
    }

    /// The news headlines of `contract` as they come (`News::ticks`).
    #[napi]
    pub fn news_ticks(
        &self,
        contract: Value,
        provider: Option<String>,
    ) -> Result<NewsTickStreamCore> {
        let contract: Contract = from_json(contract, "The contract")?;
        let stream = self.client.news().ticks(&contract, provider.as_deref());
        Ok(NewsTickStreamCore(Stream::new(stream.map_err(err)?)))
    }

    /// The order ids that TWS binds to orders from now on (`Orders::bound`).
    #[napi]
    pub fn order_bound(&self) -> OrderBoundStreamCore {
        OrderBoundStreamCore(Stream::new(self.client.orders().bound()))
    }

    #[napi]
    pub fn bulletins(&self, all: bool) -> Result<BulletinStreamCore> {
        let stream = self.client.news().bulletins(all);
        Ok(BulletinStreamCore(Stream::new(stream.map_err(err)?)))
    }

    #[napi]
    pub fn subscribe_display_group(&self, group_id: i32) -> Result<DisplayGroupStreamCore> {
        let stream = self
            .client
            .display_groups()
            .subscribe(group_id)
            .map_err(err)?;
        Ok(DisplayGroupStreamCore {
            handle: stream.handle(),
            contracts: Stream::new(stream),
        })
    }

    #[napi]
    pub fn place(&self, contract: Value, order: Value) -> Result<TradeHandleCore> {
        let contract: Contract = from_json(contract, "The contract")?;
        let order: Order = from_json(order, "The order")?;
        let trade = self.client.orders().place(&contract, order).map_err(err)?;
        Ok(TradeHandleCore { trade })
    }

    #[napi]
    pub fn open_trades(&self) -> Vec<TradeHandleCore> {
        let trades = self.client.orders().open();
        trades
            .into_iter()
            .map(|trade| TradeHandleCore { trade })
            .collect()
    }

    #[napi]
    pub async fn all_open(&self) -> Result<Vec<TradeHandleCore>> {
        let trades = self.client.orders().all_open().await.map_err(err)?;
        Ok(trades
            .into_iter()
            .map(|trade| TradeHandleCore { trade })
            .collect())
    }
}

source!(QuoteStream, err, |s| s.latest());
source!(DepthStream, err, |s| s.latest());
source!(TickStream, err);
source!(BarStream, err);
source!(PnlStream, err, |s| s.latest());
source!(ScanStream, err);
source!(BulletinStream, err);
source!(AccountValueStream, err);
source!(AccountUpdateStream, err, |s| s.latest());
source!(PositionStream, err, |s| s.latest());
source!(ModelPositionStream, err);
source!(NewsTickStream, err);
source!(OrderBoundStream, err);

impl Source for TradeUpdates {
    async fn pull(&mut self) -> Option<Result<Value>> {
        Some(to_json(&self.next().await?))
    }
}

stream_class!(
    /// A quote stream (`ibkit::QuoteStream`).
    QuoteStreamCore(QuoteStream),
    latest
);
stream_class!(
    /// An order book stream (`ibkit::DepthStream`).
    DepthStreamCore(DepthStream),
    latest
);
stream_class!(
    /// A tick-by-tick stream (`ibkit::TickStream`).
    TickStreamCore(TickStream)
);
stream_class!(
    /// A bar stream (`ibkit::BarStream`).
    BarStreamCore(BarStream)
);
stream_class!(
    /// A P&L stream (`ibkit::PnlStream`).
    PnlStreamCore(PnlStream),
    latest
);
stream_class!(
    /// A scanner stream (`ibkit::ScanStream`).
    ScanStreamCore(ScanStream)
);
stream_class!(
    /// A news bulletin stream (`ibkit::BulletinStream`).
    BulletinStreamCore(BulletinStream)
);
stream_class!(
    /// An account value stream (`ibkit::AccountValueStream`).
    AccountValueStreamCore(AccountValueStream)
);
stream_class!(
    /// An account update stream (`ibkit::AccountUpdateStream`).
    AccountUpdateStreamCore(AccountUpdateStream),
    latest
);
stream_class!(
    /// A position stream (`ibkit::PositionStream`).
    PositionStreamCore(PositionStream),
    latest
);
stream_class!(
    /// A model position stream (`ibkit::ModelPositionStream`).
    ModelPositionStreamCore(ModelPositionStream)
);
stream_class!(
    /// A news headline stream (`ibkit::NewsTickStream`).
    NewsTickStreamCore(NewsTickStream)
);
stream_class!(
    /// An order binding stream (`ibkit::OrderBoundStream`).
    OrderBoundStreamCore(OrderBoundStream)
);
stream_class!(
    /// The updates of one trade (`ibkit::TradeUpdates`).
    TradeUpdatesCore(TradeUpdates)
);

source!(DisplayGroupStream, err);

/// A display group stream (`ibkit::DisplayGroupStream`) and its handle, which
/// updates the group while a `next` holds the stream.
#[napi]
pub struct DisplayGroupStreamCore {
    contracts: Stream<DisplayGroupStream>,
    handle: DisplayGroupHandle,
}

#[napi]
impl DisplayGroupStreamCore {
    /// The group's next contract, or `null` once the stream is closed or ended.
    #[napi]
    pub async fn next(&self) -> Result<Value> {
        self.contracts.next().await
    }

    #[napi]
    pub fn update(&self, contract: Value) -> Result<()> {
        let contract: DisplayGroupContract = from_json(contract, "The display group contract")?;
        self.handle.update(&contract).map_err(err)
    }

    /// Unsubscribe before returning; a pending `next` resolves with `null`.
    #[napi]
    pub fn close(&self) {
        self.contracts.close();
    }
}

/// A placed order (`ibkit::Trade`).
#[napi]
pub struct TradeHandleCore {
    trade: Trade,
}

#[napi]
impl TradeHandleCore {
    #[napi]
    pub fn order_id(&self) -> i32 {
        self.trade.order_id()
    }
    #[napi]
    pub fn contract(&self) -> Result<Value> {
        to_json(&self.trade.contract())
    }
    /// The order as last sent, in the wire form.
    #[napi]
    pub fn order(&self) -> Result<Value> {
        to_json(&self.trade.order())
    }
    #[napi]
    pub fn status(&self) -> Result<Value> {
        to_json(&self.trade.status())
    }
    #[napi]
    pub fn filled(&self) -> f64 {
        self.trade.filled()
    }
    #[napi]
    pub fn remaining(&self) -> f64 {
        self.trade.remaining()
    }
    #[napi]
    pub fn avg_fill_price(&self) -> Option<f64> {
        self.trade.avg_fill_price()
    }
    #[napi]
    pub fn fills(&self) -> Result<Value> {
        to_json(&self.trade.fills())
    }
    /// The final status; fails when TWS rejected the order.
    #[napi]
    pub async fn done(&self) -> Result<Value> {
        to_json(&self.trade.done().await.map_err(err)?)
    }
    /// Status changes and fills since the order was placed, then new ones.
    #[napi]
    pub fn updates(&self) -> TradeUpdatesCore {
        TradeUpdatesCore(Stream::new(self.trade.updates()))
    }
    /// Send `order` (the wire form) as the new version of this order.
    #[napi]
    pub fn modify(&self, order: Value) -> Result<()> {
        let order: Order = from_json(order, "The order")?;
        self.trade.modify(order).map_err(err)
    }
    #[napi]
    pub fn cancel(&self) -> Result<()> {
        self.trade.cancel().map_err(err)
    }
    #[napi]
    pub fn cancel_with(&self, options: Value) -> Result<()> {
        let options: CancelOptions = from_json(options, "The cancel options")?;
        self.trade.cancel_with(&options).map_err(err)
    }
    /// The OrderState of TWS's latest openOrder message; `null` before one.
    #[napi]
    pub fn order_state(&self) -> Result<Value> {
        to_json(&self.trade.order_state())
    }
    #[napi]
    pub fn last_fill_price(&self) -> Option<f64> {
        self.trade.last_fill_price()
    }
    #[napi]
    pub fn why_held(&self) -> Option<String> {
        self.trade.why_held()
    }
    #[napi]
    pub fn market_cap_price(&self) -> Option<f64> {
        self.trade.market_cap_price()
    }
    #[napi]
    pub fn advanced_reject(&self) -> Option<String> {
        self.trade.advanced_reject()
    }
}
