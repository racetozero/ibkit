//! The FIX client API (`ibkit_fix::Client`) for `@ibkit/node/fix`. Values
//! cross as JSON in the serde form of the `ibkit_fix` types.

use crate::stream::{Source, Stream, stream_class};
use crate::{from_json, invalid, kind_error, to_json};
use ibkit::{Contract, ErrorKind, Order};
use ibkit_fix::{
    AdjustableStop, Algo, AllocationAck, AuctionStrategy, Bulletin, ConditionAction,
    ExecutionReport, ExerciseType, Extras, Feed, IbOrder, Leg, Message, Mifir, OcaType, PegBest,
    PegToBenchmark, PegToStock, ShortSale, Side, TradeUpdates, Trail, TriggerMethod, Volatility,
};
use napi::Result;
use napi_derive::napi;
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;

pub(crate) fn fix_err(e: ibkit_fix::Error) -> napi::Error {
    use ibkit_fix::Error as E;
    let message = e.to_string();
    match e {
        E::Invalid(m) => invalid(m),
        E::Connect { .. } | E::Disconnected(_) => kind_error(ErrorKind::Connection.name(), message),
        E::Logon(_) => kind_error("LogonError", message),
        E::NotConnected => kind_error("NotConnectedError", message),
        E::Timeout { .. } => kind_error(ErrorKind::Timeout.name(), message),
        E::OrderRejected {
            cl_ord_id,
            code,
            message: reason,
        } => kind_error(
            "FixOrderRejectedError",
            json!({"clOrdId": cl_ord_id, "code": code, "reason": reason, "message": message}),
        ),
        E::CancelRejected {
            cl_ord_id,
            request,
            code,
            message: reason,
        } => kind_error(
            "CancelRejectedError",
            json!({"clOrdId": cl_ord_id, "request": request, "code": code, "reason": reason, "message": message}),
        ),
        E::AllocationRejected {
            alloc_id,
            code,
            message: reason,
        } => kind_error(
            "AllocationRejectedError",
            json!({"allocId": alloc_id, "code": code, "reason": reason, "message": message}),
        ),
    }
}

// ---- connect -------------------------------------------------------------------

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OnBehalfOf {
    comp_id: String,
    #[serde(default)]
    sub_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TlsArgs {
    ca_file: String,
    #[serde(default)]
    server_name: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ConnectArgs {
    host: String,
    port: u16,
    sender_comp_id: String,
    target_comp_id: String,
    sender_sub_id: Option<String>,
    target_sub_id: Option<String>,
    on_behalf_of: Option<OnBehalfOf>,
    account: String,
    tls: Option<TlsArgs>,
    store: Option<String>,
    /// Seconds.
    heartbeat: f64,
    reset_on_logon: bool,
    compression: bool,
    /// Seconds.
    timeout: f64,
    /// Seconds; `null` waits forever.
    request_timeout: Option<f64>,
    /// Seconds between logon attempts; `null` does not reconnect.
    reconnect: Option<f64>,
    sender_location_id: Option<String>,
    /// Extra Logon (35=A) fields.
    logon_fields: Vec<(u32, String)>,
    /// Seconds an incoming SendingTime may differ from the local clock;
    /// `null` does not check.
    max_latency: Option<f64>,
}

/// The rustls client configuration that trusts the certificates in the PEM
/// file `path`.
fn tls_config(path: &str) -> Result<Arc<ibkit_fix::rustls::ClientConfig>> {
    use ibkit_fix::rustls;
    use rustls::pki_types::CertificateDer;
    use rustls::pki_types::pem::PemObject;
    let mut roots = rustls::RootCertStore::empty();
    let certs = CertificateDer::pem_file_iter(path)
        .and_then(|it| it.collect::<std::result::Result<Vec<_>, _>>())
        .map_err(|e| {
            invalid(format!(
                "Cannot read PEM certificates from tls.caFile={path:?}: {e}. Give a file with the CA or server certificate in PEM form."
            ))
        })?;
    for cert in certs {
        roots.add(cert).map_err(|e| {
            invalid(format!(
                "tls.caFile={path:?} holds a certificate that rustls rejects: {e}. Give the CA or server certificate in PEM form."
            ))
        })?;
    }
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| kind_error(ErrorKind::Other.name(), e))?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(Arc::new(config))
}

/// Log on to IB's FIX gateway (`ibkit_fix::Client::connect`).
#[napi]
pub async fn fix_connect(args: Value) -> Result<FixClientCore> {
    let a: ConnectArgs = from_json(args, "The FIX connect options")?;
    let seconds = crate::client::seconds;
    let request_timeout = match a.request_timeout {
        Some(t) => Some(seconds(t, "requestTimeout")?),
        None => None,
    };
    let mut connect = ibkit_fix::Client::connect(&format!("{}:{}", a.host, a.port))
        .sender_comp_id(&a.sender_comp_id)
        .target_comp_id(&a.target_comp_id)
        .account(&a.account)
        .heartbeat(seconds(a.heartbeat, "heartbeat")?)
        .reset_on_logon(a.reset_on_logon)
        .compression(a.compression)
        .timeout(seconds(a.timeout, "timeout")?)
        .request_timeout(request_timeout)
        .logon_fields(a.logon_fields)
        .max_latency(match a.max_latency {
            Some(s) => Some(seconds(s, "maxLatency")?),
            None => None,
        });
    if let Some(id) = &a.sender_sub_id {
        connect = connect.sender_sub_id(id);
    }
    if let Some(id) = &a.target_sub_id {
        connect = connect.target_sub_id(id);
    }
    if let Some(o) = &a.on_behalf_of {
        connect = connect.on_behalf_of(&o.comp_id, o.sub_id.as_deref());
    }
    if let Some(tls) = &a.tls {
        let name = tls.server_name.as_deref().unwrap_or(&a.host);
        connect = connect.tls(name, tls_config(&tls.ca_file)?);
    }
    if let Some(path) = a.store {
        connect = connect.store(path);
    }
    if let Some(delay) = a.reconnect {
        connect = connect.reconnect(seconds(delay, "reconnect")?);
    }
    if let Some(location) = &a.sender_location_id {
        connect = connect.sender_location_id(location);
    }
    Ok(FixClientCore {
        client: connect.await.map_err(fix_err)?,
    })
}

// ---- orders --------------------------------------------------------------------

/// Build an order with IB's FIX order types and features (`ibkit_fix::IbOrder`
/// and the TWS `Order` constructors): `method` names the constructor, or the
/// builder method to apply to `order`.
#[napi]
pub fn fix_order(method: String, order: Option<Value>, args: Vec<Value>) -> Result<Value> {
    let base =
        || -> Result<Order> { from_json(order.clone().unwrap_or_else(|| json!({})), "The order") };
    dispatch!(method, args, "Order", {
        "market" => |s: Side, quantity: f64| Order::market(s, quantity),
        "limit" => |s: Side, quantity: f64, limit: f64| Order::limit(s, quantity, limit),
        "stop" => |s: Side, quantity: f64, stop: f64| Order::stop(s, quantity, stop),
        "stopLimit" => |s: Side, quantity: f64, limit: f64, stop: f64| Order::stop_limit(s, quantity, limit, stop),
        "marketOnClose" => |s: Side, quantity: f64| Order::market_on_close(s, quantity),
        "limitOnClose" => |s: Side, quantity: f64, limit: f64| Order::limit_on_close(s, quantity, limit),
        "marketIfTouched" => |s: Side, quantity: f64, trigger: f64| Order::market_if_touched(s, quantity, trigger),
        "limitIfTouched" => |s: Side, quantity: f64, trigger: f64, limit: f64| Order::limit_if_touched(s, quantity, trigger, limit),
        "relative" => |s: Side, quantity: f64, offset: f64, limit: f64| Order::relative(s, quantity, offset, limit),
        "marketPeg" => |s: Side, quantity: f64, offset: f64| Order::market_peg(s, quantity, offset),
        "midpointPeg" => |s: Side, quantity: f64, limit: f64| Order::midpoint_peg(s, quantity, limit),
        "passiveRelative" => |s: Side, quantity: f64, offset: f64, limit: f64| Order::passive_relative(s, quantity, offset, limit),
        "pegToBest" => |s: Side, quantity: f64, limit: f64, options: Option<PegBest>| Order::peg_to_best(s, quantity, limit, options.unwrap_or_default()),
        "pegToStock" => |s: Side, quantity: f64, peg: PegToStock| Order::peg_to_stock(s, quantity, peg),
        "pegToBenchmark" => |s: Side, quantity: f64, peg: PegToBenchmark| Order::peg_to_benchmark(s, quantity, peg),
        "trailingStop" => |s: Side, quantity: f64, trail: Trail| Order::trailing_stop(s, quantity, trail),
        "trailingStopLimit" => |s: Side, quantity: f64, limit: f64, trail: Trail, limit_offset: f64|
            Order::trailing_stop_limit(s, quantity, limit, trail, limit_offset),
        "snapToMarket" => |s: Side, quantity: f64, offset: f64| Order::snap_to_market(s, quantity, offset),
        "snapToMidpoint" => |s: Side, quantity: f64, offset: f64| Order::snap_to_midpoint(s, quantity, offset),
        "midprice" => |s: Side, quantity: f64, price_cap: Option<f64>| Order::midprice(s, quantity, price_cap),
        "volatility" => |s: Side, quantity: f64, volatility: Volatility| Order::volatility(s, quantity, volatility),

        "algo" => |algo: Algo| base()?.algo(algo),
        "oca" => |group: String, kind: OcaType| base()?.oca(&group, kind),
        "adjustableStop" => |stop: AdjustableStop| base()?.adjustable_stop(stop),
        "conditions" => |conditions: Vec<ibkit::tws::types::OrderCondition>, then: ConditionAction, outside_rth: bool|
            base()?.conditions(conditions, then, outside_rth),
        "cme" => |manual: bool, operator: String| base()?.cme(manual, &operator),
        "mifir" => |mifir: Mifir| base()?.mifir(mifir),
        "shortSale" => |short_sale: ShortSale| base()?.short_sale(short_sale),
        "auction" => |strategy: AuctionStrategy| base()?.auction(strategy),
        "pairTrade" => |ratio: f64| base()?.pair_trade(ratio),
        "trigger" => |method: TriggerMethod| base()?.trigger(method),
        "atsReroute" => |seconds: i32| base()?.ats_reroute(seconds),
        "nonGuaranteed" => | | base()?.non_guaranteed(),
    })
}

/// An `AllocationAck` with its `status`, which the core computes.
fn ack_json(ack: &AllocationAck) -> Result<Value> {
    let mut json = to_json(ack)?;
    json["status"] = to_json(&ack.status())?;
    Ok(json)
}

// ---- client --------------------------------------------------------------------

/// A logged-on FIX session (`ibkit_fix::Client`).
#[napi]
pub struct FixClientCore {
    client: ibkit_fix::Client,
}

fn trades(trades: Vec<ibkit_fix::Trade>) -> Vec<FixTradeCore> {
    trades
        .into_iter()
        .map(|trade| FixTradeCore { trade })
        .collect()
}

#[napi]
impl FixClientCore {
    #[napi]
    pub fn account(&self) -> String {
        self.client.account().into()
    }
    #[napi]
    pub fn is_connected(&self) -> bool {
        self.client.is_connected()
    }
    #[napi]
    pub fn close(&self) {
        self.client.close();
    }

    /// `Orders::place`, or `Orders::place_with` when `extras` is given.
    #[napi]
    pub fn place(
        &self,
        contract: Value,
        order: Value,
        extras: Option<Value>,
    ) -> Result<FixTradeCore> {
        let contract: Contract = from_json(contract, "The contract")?;
        let order: Order = from_json(order, "The order")?;
        let orders = self.client.orders();
        let trade = match extras {
            Some(extras) => orders.place_with(&contract, order, from_json(extras, "The extras")?),
            None => orders.place(&contract, order),
        };
        Ok(FixTradeCore {
            trade: trade.map_err(fix_err)?,
        })
    }

    #[napi]
    pub fn place_combo(
        &self,
        contract: Value,
        legs: Value,
        order: Value,
        extras: Value,
    ) -> Result<FixTradeCore> {
        let contract: Contract = from_json(contract, "The combo contract")?;
        let legs: Vec<Leg> = from_json(legs, "The legs")?;
        let order: Order = from_json(order, "The order")?;
        let extras: Extras = from_json(extras, "The extras")?;
        let trade = self
            .client
            .orders()
            .place_combo(&contract, &legs, order, extras);
        Ok(FixTradeCore {
            trade: trade.map_err(fix_err)?,
        })
    }

    #[napi]
    pub fn exercise(
        &self,
        contract: Value,
        order: Value,
        kind: Value,
        revocable: bool,
    ) -> Result<FixTradeCore> {
        let contract: Contract = from_json(contract, "The contract")?;
        let kind: ExerciseType = from_json(kind, "The exercise kind")?;
        let order: Order = from_json(order, "The order")?;
        let trade = self
            .client
            .orders()
            .exercise(&contract, order, kind, revocable);
        Ok(FixTradeCore {
            trade: trade.map_err(fix_err)?,
        })
    }

    #[napi]
    pub async fn preview(&self, contract: Value, order: Value) -> Result<Value> {
        let contract: Contract = from_json(contract, "The contract")?;
        let order: Order = from_json(order, "The order")?;
        let preview = self.client.orders().preview(&contract, order).await;
        to_json(&preview.map_err(fix_err)?)
    }

    #[napi]
    pub async fn status(&self) -> Result<Vec<FixTradeCore>> {
        Ok(trades(
            self.client.orders().status().await.map_err(fix_err)?,
        ))
    }

    #[napi]
    pub fn open(&self) -> Vec<FixTradeCore> {
        trades(self.client.orders().open())
    }

    /// `Allocations::send`, `replace` or `cancel` by `action`.
    #[napi]
    pub async fn allocate(
        &self,
        action: String,
        alloc_id: Option<String>,
        allocation: Value,
    ) -> Result<Value> {
        let allocation: ibkit_fix::Allocation = from_json(allocation, "The allocation")?;
        let allocations = self.client.allocations();
        let id = alloc_id.unwrap_or_default();
        let ack = match action.as_str() {
            "send" => allocations.send(&allocation).await,
            "replace" => allocations.replace(&id, &allocation).await,
            "cancel" => allocations.cancel(&id, &allocation).await,
            other => {
                return Err(invalid(format!(
                    "allocate got the action {other:?}; use 'send', 'replace' or 'cancel'"
                )));
            }
        };
        ack_json(&ack.map_err(fix_err)?)
    }

    /// The feed `kind`: `bulletins`, `reports`, `messages` or `acks`.
    #[napi]
    pub fn feed(&self, kind: String) -> Result<FixFeedCore> {
        let feed = match kind.as_str() {
            "bulletins" => AnyFeed::Bulletins(self.client.bulletins()),
            "reports" => AnyFeed::Reports(self.client.reports()),
            "messages" => AnyFeed::Messages(self.client.messages()),
            "acks" => AnyFeed::Acks(self.client.allocations().acks()),
            other => {
                return Err(invalid(format!(
                    "feed got {other:?}; use 'bulletins', 'reports', 'messages' or 'acks'"
                )));
            }
        };
        Ok(FixFeedCore(Stream::new(feed)))
    }

    #[napi]
    pub fn send(&self, msg_type: String, fields: Value) -> Result<()> {
        let mut message = Message::new(&msg_type);
        message.fields = from_json(fields, "The FIX fields ([tag, value] pairs)")?;
        self.client.send(message).map_err(fix_err)
    }
}

enum AnyFeed {
    Bulletins(Feed<Bulletin>),
    Reports(Feed<ExecutionReport>),
    Messages(Feed<Message>),
    Acks(Feed<AllocationAck>),
}

impl Source for AnyFeed {
    async fn pull(&mut self) -> Option<Result<Value>> {
        Some(match self {
            AnyFeed::Bulletins(f) => to_json(&f.next().await?),
            AnyFeed::Reports(f) => to_json(&f.next().await?),
            AnyFeed::Messages(f) => to_json(&f.next().await?),
            AnyFeed::Acks(f) => ack_json(&f.next().await?),
        })
    }
}

impl Source for TradeUpdates {
    async fn pull(&mut self) -> Option<Result<Value>> {
        Some(to_json(&self.next().await?))
    }
}

stream_class!(
    /// What IB sends on a FIX session (`ibkit_fix::Feed`).
    FixFeedCore(AnyFeed)
);
stream_class!(
    /// The updates of one FIX trade (`ibkit_fix::TradeUpdates`).
    FixTradeUpdatesCore(TradeUpdates)
);

/// A placed FIX order (`ibkit_fix::Trade`).
#[napi]
pub struct FixTradeCore {
    trade: ibkit_fix::Trade,
}

#[napi]
impl FixTradeCore {
    #[napi]
    pub fn cl_ord_id(&self) -> String {
        self.trade.cl_ord_id()
    }
    #[napi]
    pub fn cl_ord_ids(&self) -> Vec<String> {
        self.trade.cl_ord_ids()
    }
    #[napi]
    pub fn order_id(&self) -> String {
        self.trade.order_id()
    }
    #[napi]
    pub fn contract(&self) -> Result<Value> {
        to_json(&self.trade.contract())
    }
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
    #[napi]
    pub fn reports(&self) -> Result<Value> {
        to_json(&self.trade.reports())
    }
    /// The final status; fails when IB rejected the order.
    #[napi]
    pub async fn done(&self) -> Result<Value> {
        to_json(&self.trade.done().await.map_err(fix_err)?)
    }
    #[napi]
    pub fn updates(&self) -> FixTradeUpdatesCore {
        FixTradeUpdatesCore(Stream::new(self.trade.updates()))
    }
    #[napi]
    pub async fn modify(&self, order: Value) -> Result<()> {
        let order: Order = from_json(order, "The order")?;
        self.trade.modify(order).await.map_err(fix_err)
    }
    #[napi]
    pub async fn pause(&self) -> Result<()> {
        self.trade.pause().await.map_err(fix_err)
    }
    #[napi]
    pub async fn resume(&self) -> Result<()> {
        self.trade.resume().await.map_err(fix_err)
    }
    #[napi]
    pub async fn cancel(&self) -> Result<()> {
        self.trade.cancel().await.map_err(fix_err)
    }
    #[napi]
    pub async fn refresh(&self) -> Result<Value> {
        to_json(&self.trade.refresh().await.map_err(fix_err)?)
    }
}
