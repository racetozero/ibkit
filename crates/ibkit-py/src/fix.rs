//! Cores of the `ibkit.fix` API over `ibkit_fix::Client`.
//!
//! Values cross as the camelCase serde form of the `ibkit_fix` types, as in
//! the TWS cores; the Python package `ibkit.fix` turns them into its data
//! classes.

use crate::client::{run, seconds};
use crate::errors::{
    AllocationRejectedError, CancelRejectedError, ConnectionError, FixOrderRejectedError,
    IbkitError, InvalidArgumentError, LogonError, NotConnectedError, TimeoutError,
};
use crate::{from_py, to_py};
use ibkit::{Contract, Order};
use ibkit_fix::{
    AdjustableStop, Algo, AllocationAck, AuctionStrategy, Bulletin, ConditionAction,
    ExecutionReport, Feed, IbOrder, Message, Mifir, OcaType, PegBest, PegToBenchmark, PegToStock,
    ShortSale, Side, TradeUpdates, Trail, TriggerMethod, Volatility,
};
use pyo3::prelude::*;
use pyo3::types::PyList;
use serde::Deserialize;
use serde_json::Value;
use std::sync::Arc;
use tokio::sync::watch;

fn fix_err(e: ibkit_fix::Error) -> PyErr {
    use ibkit_fix::Error as E;
    let message = e.to_string();
    match e {
        E::Invalid(m) => InvalidArgumentError::new_err(m),
        E::Connect { .. } | E::Disconnected(_) => ConnectionError::new_err(message),
        E::Logon(_) => LogonError::new_err(message),
        E::NotConnected => NotConnectedError::new_err(message),
        E::Timeout { .. } => TimeoutError::new_err(message),
        E::OrderRejected {
            cl_ord_id,
            code,
            message: reason,
        } => FixOrderRejectedError::new_err((cl_ord_id, code, reason)),
        E::CancelRejected {
            cl_ord_id,
            request,
            code,
            message: reason,
        } => CancelRejectedError::new_err((cl_ord_id, request, code, reason)),
        E::AllocationRejected {
            alloc_id,
            code,
            message: reason,
        } => AllocationRejectedError::new_err((alloc_id, code, reason)),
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
    /// Seconds; `None` waits forever.
    request_timeout: Option<f64>,
    /// Seconds between logon attempts; `None` does not reconnect.
    reconnect: Option<f64>,
    sender_location_id: Option<String>,
    logon_fields: Vec<(u32, String)>,
    /// Seconds; `None` skips the SendingTime check.
    max_latency: Option<f64>,
}

/// The rustls client configuration that trusts the certificates in the PEM
/// file `path`.
fn tls_config(path: &str) -> PyResult<Arc<ibkit_fix::rustls::ClientConfig>> {
    use ibkit_fix::rustls;
    use rustls::pki_types::CertificateDer;
    use rustls::pki_types::pem::PemObject;
    let mut roots = rustls::RootCertStore::empty();
    let certs = CertificateDer::pem_file_iter(path)
        .and_then(|it| it.collect::<std::result::Result<Vec<_>, _>>())
        .map_err(|e| {
            InvalidArgumentError::new_err(format!(
                "cannot read PEM certificates from Tls(ca_file={path:?}): {e}; give a file with the CA or server certificate in PEM form"
            ))
        })?;
    for cert in certs {
        roots.add(cert).map_err(|e| {
            InvalidArgumentError::new_err(format!(
                "Tls(ca_file={path:?}) holds a certificate that rustls rejects: {e}; give the CA or server certificate in PEM form"
            ))
        })?;
    }
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| IbkitError::new_err(e.to_string()))?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(Arc::new(config))
}

/// Read argument `index` of `method` as `T`.
fn arg<T: serde::de::DeserializeOwned>(
    args: &[Bound<'_, PyAny>],
    index: usize,
    method: &str,
) -> PyResult<T> {
    match args.get(index) {
        Some(value) => from_py(value, &format!("argument {} of Order.{method}", index + 1)),
        None => Err(InvalidArgumentError::new_err(format!(
            "Order.{method} got {} arguments and needs more; pass every argument of the Python method",
            args.len()
        ))),
    }
}

/// Dispatch `method` to one arm; each arm names its typed arguments.
macro_rules! dispatch {
    ($method:expr, $args:expr, { $( $name:literal => |$($a:ident : $t:ty),*| $body:expr ),* $(,)? }) => {{
        let method: &str = $method;
        match method {
            $( $name => {
                let mut _index = 0usize;
                $( let $a: $t = arg($args, _index, $name)?; _index += 1; )*
                $body
            } )*
            other => Err(InvalidArgumentError::new_err(format!(
                "Order has no FIX builder {other:?}; use a method of ibkit.fix.Order"
            ))),
        }
    }};
}

/// Build an order with IB's FIX order types and features (`ibkit_fix::IbOrder`
/// and the TWS `Order` constructors): `method` names the constructor, or the
/// builder method to apply to `order`. Returns the wire order.
#[pyfunction]
#[pyo3(signature = (method, order, args))]
pub fn fix_order(
    py: Python<'_>,
    method: &str,
    order: Option<&Bound<'_, PyAny>>,
    args: Vec<Bound<'_, PyAny>>,
) -> PyResult<Py<PyAny>> {
    let base = || -> PyResult<Order> {
        match order {
            Some(o) => from_py(o, "the order"),
            None => Ok(Order::default()),
        }
    };
    let args = &args[..];
    let built: PyResult<Order> = dispatch!(method, args, {
        "market" => |s: Side, quantity: f64| Ok(Order::market(s, quantity)),
        "limit" => |s: Side, quantity: f64, limit: f64| Ok(Order::limit(s, quantity, limit)),
        "stop" => |s: Side, quantity: f64, stop: f64| Ok(Order::stop(s, quantity, stop)),
        "stop_limit" => |s: Side, quantity: f64, limit: f64, stop: f64| Ok(Order::stop_limit(s, quantity, limit, stop)),
        "market_on_close" => |s: Side, quantity: f64| Ok(Order::market_on_close(s, quantity)),
        "limit_on_close" => |s: Side, quantity: f64, limit: f64| Ok(Order::limit_on_close(s, quantity, limit)),
        "market_if_touched" => |s: Side, quantity: f64, trigger: f64| Ok(Order::market_if_touched(s, quantity, trigger)),
        "limit_if_touched" => |s: Side, quantity: f64, trigger: f64, limit: f64| Ok(Order::limit_if_touched(s, quantity, trigger, limit)),
        "relative" => |s: Side, quantity: f64, offset: f64, limit: f64| Ok(Order::relative(s, quantity, offset, limit)),
        "market_peg" => |s: Side, quantity: f64, offset: f64| Ok(Order::market_peg(s, quantity, offset)),
        "midpoint_peg" => |s: Side, quantity: f64, limit: f64| Ok(Order::midpoint_peg(s, quantity, limit)),
        "passive_relative" => |s: Side, quantity: f64, offset: f64, limit: f64| Ok(Order::passive_relative(s, quantity, offset, limit)),
        "peg_to_best" => |s: Side, quantity: f64, limit: f64, options: PegBest| Ok(Order::peg_to_best(s, quantity, limit, options)),
        "peg_to_stock" => |s: Side, quantity: f64, peg: PegToStock| Ok(Order::peg_to_stock(s, quantity, peg)),
        "peg_to_benchmark" => |s: Side, quantity: f64, peg: PegToBenchmark| Ok(Order::peg_to_benchmark(s, quantity, peg)),
        "trailing_stop" => |s: Side, quantity: f64, trail: Trail| Ok(Order::trailing_stop(s, quantity, trail)),
        "trailing_stop_limit" => |s: Side, quantity: f64, limit: f64, trail: Trail, limit_offset: f64|
            Ok(Order::trailing_stop_limit(s, quantity, limit, trail, limit_offset)),
        "snap_to_market" => |s: Side, quantity: f64, offset: f64| Ok(Order::snap_to_market(s, quantity, offset)),
        "snap_to_midpoint" => |s: Side, quantity: f64, offset: f64| Ok(Order::snap_to_midpoint(s, quantity, offset)),
        "midprice" => |s: Side, quantity: f64, price_cap: Option<f64>| Ok(Order::midprice(s, quantity, price_cap)),
        "volatility" => |s: Side, quantity: f64, volatility: Volatility| Ok(Order::volatility(s, quantity, volatility)),

        "algo" => |algo: Algo| Ok(base()?.algo(algo)),
        "oca" => |group: String, kind: OcaType| Ok(base()?.oca(&group, kind)),
        "adjustable_stop" => |stop: AdjustableStop| Ok(base()?.adjustable_stop(stop)),
        "conditions" => |conditions: Vec<ibkit::tws::types::OrderCondition>, then: ConditionAction, outside_rth: bool|
            Ok(base()?.conditions(conditions, then, outside_rth)),
        "cme" => |manual: bool, operator: String| Ok(base()?.cme(manual, &operator)),
        "mifir" => |mifir: Mifir| Ok(base()?.mifir(mifir)),
        "short_sale" => |short_sale: ShortSale| Ok(base()?.short_sale(short_sale)),
        "auction" => |strategy: AuctionStrategy| Ok(base()?.auction(strategy)),
        "pair_trade" => |ratio: f64| Ok(base()?.pair_trade(ratio)),
        "trigger" => |method: TriggerMethod| Ok(base()?.trigger(method)),
        "ats_reroute" => |seconds: i32| Ok(base()?.ats_reroute(seconds)),
        "non_guaranteed" => | | Ok(base()?.non_guaranteed()),
    });
    to_py(py, &built?)
}

/// An AllocationAck with its `status` (which `AllocationAck::status`
/// reads from AllocStatus, 87).
fn ack_json(ack: &AllocationAck) -> PyResult<Value> {
    let mut value = to_value(ack)?;
    value["status"] = to_value(&ack.status())?;
    Ok(value)
}

fn to_value<T: serde::Serialize + ?Sized>(v: &T) -> PyResult<Value> {
    serde_json::to_value(v).map_err(|e| {
        InvalidArgumentError::new_err(format!(
            "a FIX value cannot be written as JSON: {e}; report it to ibkit"
        ))
    })
}

// ---- client --------------------------------------------------------------------

/// A logged-on FIX session (`ibkit_fix::Client`).
#[pyclass(frozen, module = "ibkit._ibkit")]
pub struct FixClientCore(ibkit_fix::Client);

fn trades(py: Python<'_>, trades: Vec<ibkit_fix::Trade>) -> PyResult<Py<PyAny>> {
    let cores = trades
        .into_iter()
        .map(|t| Py::new(py, FixTradeCore(t)))
        .collect::<PyResult<Vec<_>>>()?;
    Ok(PyList::new(py, cores)?.into_any().unbind())
}

#[pymethods]
impl FixClientCore {
    /// Log on with the camelCase options of `ibkit.fix.connect`.
    #[staticmethod]
    #[pyo3(signature = (options, blocking))]
    fn connect(py: Python<'_>, options: &Bound<'_, PyAny>, blocking: bool) -> PyResult<Py<PyAny>> {
        let a: ConnectArgs = from_py(options, "the FIX connect options")?;
        let mut connect = ibkit_fix::Client::connect(&format!("{}:{}", a.host, a.port))
            .sender_comp_id(&a.sender_comp_id)
            .target_comp_id(&a.target_comp_id)
            .account(&a.account)
            .heartbeat(seconds("heartbeat", a.heartbeat)?)
            .reset_on_logon(a.reset_on_logon)
            .compression(a.compression)
            .timeout(seconds("timeout", a.timeout)?)
            .logon_fields(a.logon_fields)
            .max_latency(
                a.max_latency
                    .map(|t| seconds("max_latency", t))
                    .transpose()?,
            )
            .request_timeout(
                a.request_timeout
                    .map(|t| seconds("request_timeout", t))
                    .transpose()?,
            );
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
            connect = connect.reconnect(seconds("reconnect", delay)?);
        }
        if let Some(location) = &a.sender_location_id {
            connect = connect.sender_location_id(location);
        }
        run(py, blocking, async move {
            let client = connect.await.map_err(fix_err)?;
            Python::attach(|py| Ok(Py::new(py, FixClientCore(client))?.into_any()))
        })
    }

    fn account(&self) -> String {
        self.0.account().into()
    }

    fn is_connected(&self) -> bool {
        self.0.is_connected()
    }

    fn close(&self) {
        self.0.close();
    }

    /// `Orders::place`, or `Orders::place_with` when `extras` is given.
    #[pyo3(signature = (contract, order, extras))]
    fn place(
        &self,
        contract: &Bound<'_, PyAny>,
        order: &Bound<'_, PyAny>,
        extras: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<FixTradeCore> {
        let contract: Contract = from_py(contract, "contract")?;
        let order: Order = from_py(order, "order")?;
        let orders = self.0.orders();
        let trade = match extras {
            Some(extras) => orders.place_with(&contract, order, from_py(extras, "extras")?),
            None => orders.place(&contract, order),
        };
        Ok(FixTradeCore(trade.map_err(fix_err)?))
    }

    fn place_combo(
        &self,
        contract: &Bound<'_, PyAny>,
        legs: &Bound<'_, PyAny>,
        order: &Bound<'_, PyAny>,
        extras: &Bound<'_, PyAny>,
    ) -> PyResult<FixTradeCore> {
        let contract: Contract = from_py(contract, "the combo contract")?;
        let legs: Vec<ibkit_fix::Leg> = from_py(legs, "legs")?;
        let trade = self.0.orders().place_combo(
            &contract,
            &legs,
            from_py(order, "order")?,
            from_py(extras, "extras")?,
        );
        Ok(FixTradeCore(trade.map_err(fix_err)?))
    }

    fn exercise(
        &self,
        contract: &Bound<'_, PyAny>,
        order: &Bound<'_, PyAny>,
        kind: &Bound<'_, PyAny>,
        revocable: bool,
    ) -> PyResult<FixTradeCore> {
        let contract: Contract = from_py(contract, "contract")?;
        let kind: ibkit_fix::ExerciseType = from_py(kind, "kind")?;
        let trade = self
            .0
            .orders()
            .exercise(&contract, from_py(order, "order")?, kind, revocable);
        Ok(FixTradeCore(trade.map_err(fix_err)?))
    }

    #[pyo3(signature = (contract, order, blocking))]
    fn preview(
        &self,
        py: Python<'_>,
        contract: &Bound<'_, PyAny>,
        order: &Bound<'_, PyAny>,
        blocking: bool,
    ) -> PyResult<Py<PyAny>> {
        let contract: Contract = from_py(contract, "contract")?;
        let order: Order = from_py(order, "order")?;
        let client = self.0.clone();
        run(py, blocking, async move {
            let preview = client
                .orders()
                .preview(&contract, order)
                .await
                .map_err(fix_err)?;
            Python::attach(|py| to_py(py, &preview))
        })
    }

    #[pyo3(signature = (blocking))]
    fn status(&self, py: Python<'_>, blocking: bool) -> PyResult<Py<PyAny>> {
        let client = self.0.clone();
        run(py, blocking, async move {
            let found = client.orders().status().await.map_err(fix_err)?;
            Python::attach(|py| trades(py, found))
        })
    }

    fn open(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        trades(py, self.0.orders().open())
    }

    /// `Allocations::send`, `replace` or `cancel` by `action`.
    #[pyo3(signature = (action, alloc_id, allocation, blocking))]
    fn allocate(
        &self,
        py: Python<'_>,
        action: String,
        alloc_id: String,
        allocation: &Bound<'_, PyAny>,
        blocking: bool,
    ) -> PyResult<Py<PyAny>> {
        let allocation: ibkit_fix::Allocation = from_py(allocation, "allocation")?;
        let client = self.0.clone();
        run(py, blocking, async move {
            let allocations = client.allocations();
            let ack = match action.as_str() {
                "send" => allocations.send(&allocation).await,
                "replace" => allocations.replace(&alloc_id, &allocation).await,
                _ => allocations.cancel(&alloc_id, &allocation).await,
            };
            let ack = ack_json(&ack.map_err(fix_err)?)?;
            Python::attach(|py| to_py(py, &ack))
        })
    }

    /// The feed `kind`: `bulletins`, `reports`, `messages` or `acks`.
    fn feed(&self, kind: &str) -> PyResult<FixFeedCore> {
        let feed = match kind {
            "bulletins" => AnyFeed::Bulletins(self.0.bulletins()),
            "reports" => AnyFeed::Reports(self.0.reports()),
            "messages" => AnyFeed::Messages(self.0.messages()),
            "acks" => AnyFeed::Acks(self.0.allocations().acks()),
            other => {
                return Err(InvalidArgumentError::new_err(format!(
                    "feed got {other:?}; use 'bulletins', 'reports', 'messages' or 'acks'"
                )));
            }
        };
        Ok(FixFeedCore {
            feed: Arc::new(tokio::sync::Mutex::new(Some(feed))),
            closed: watch::Sender::new(false),
        })
    }

    fn send(&self, msg_type: &str, fields: Vec<(u32, String)>) -> PyResult<()> {
        let mut message = Message::new(msg_type);
        message.fields = fields;
        self.0.send(message).map_err(fix_err)
    }
}

enum AnyFeed {
    Bulletins(Feed<Bulletin>),
    Reports(Feed<ExecutionReport>),
    Messages(Feed<Message>),
    Acks(Feed<AllocationAck>),
    Updates(TradeUpdates),
}

impl AnyFeed {
    async fn next(&mut self) -> Option<PyResult<Value>> {
        Some(match self {
            AnyFeed::Bulletins(f) => to_value(&f.next().await?),
            AnyFeed::Reports(f) => to_value(&f.next().await?),
            AnyFeed::Messages(f) => to_value(&f.next().await?),
            AnyFeed::Acks(f) => ack_json(&f.next().await?),
            AnyFeed::Updates(u) => to_value(&u.next().await?),
        })
    }
}

/// What IB sends on a FIX session (`ibkit_fix::Feed`), or the updates of
/// one trade. `next` holds the lock while it waits; `close` ends it.
#[pyclass(frozen, module = "ibkit._ibkit")]
pub struct FixFeedCore {
    feed: Arc<tokio::sync::Mutex<Option<AnyFeed>>>,
    closed: watch::Sender<bool>,
}

#[pymethods]
impl FixFeedCore {
    /// The next item; `None` once the feed has ended or is closed.
    #[pyo3(signature = (blocking))]
    fn next(&self, py: Python<'_>, blocking: bool) -> PyResult<Py<PyAny>> {
        let feed = self.feed.clone();
        let mut closed = self.closed.subscribe();
        run(py, blocking, async move {
            let item = {
                let mut feed = feed.lock().await;
                match feed.as_mut() {
                    None => None,
                    Some(f) => tokio::select! {
                        item = f.next() => item,
                        _ = closed.wait_for(|closed| *closed) => None,
                    },
                }
            };
            let item = item.transpose()?;
            Python::attach(|py| to_py(py, &item))
        })
    }

    /// Stop reading; a pending `next` returns `None`.
    fn close(&self, py: Python<'_>) {
        self.closed.send_replace(true);
        py.detach(|| self.feed.blocking_lock().take());
    }
}

/// A placed FIX order (`ibkit_fix::Trade`).
#[pyclass(frozen, module = "ibkit._ibkit")]
pub struct FixTradeCore(ibkit_fix::Trade);

#[pymethods]
impl FixTradeCore {
    fn cl_ord_id(&self) -> String {
        self.0.cl_ord_id()
    }

    fn cl_ord_ids(&self) -> Vec<String> {
        self.0.cl_ord_ids()
    }

    fn order_id(&self) -> String {
        self.0.order_id()
    }

    fn contract(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        to_py(py, &self.0.contract())
    }

    fn order(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        to_py(py, &self.0.order())
    }

    fn status(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        to_py(py, &self.0.status())
    }

    fn filled(&self) -> f64 {
        self.0.filled()
    }

    fn remaining(&self) -> f64 {
        self.0.remaining()
    }

    fn avg_fill_price(&self) -> Option<f64> {
        self.0.avg_fill_price()
    }

    fn fills(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        to_py(py, &self.0.fills())
    }

    fn reports(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        to_py(py, &self.0.reports())
    }

    /// The final status; `timeout` seconds or `None` to wait until done.
    #[pyo3(signature = (timeout, blocking))]
    fn wait(&self, py: Python<'_>, timeout: Option<f64>, blocking: bool) -> PyResult<Py<PyAny>> {
        let limit = timeout.map(|t| seconds("timeout", t)).transpose()?;
        let trade = self.0.clone();
        run(py, blocking, async move {
            let done = match limit {
                None => trade.done().await,
                Some(limit) => tokio::time::timeout(limit, trade.done())
                    .await
                    .map_err(|_| {
                        TimeoutError::new_err(format!(
                            "order {} is not done after {} s (status {:?}); wait longer, pass timeout=None to wait until it is done, or cancel it with trade.cancel()",
                            trade.cl_ord_id(),
                            limit.as_secs_f64(),
                            trade.status(),
                        ))
                    })?,
            };
            let status = done.map_err(fix_err)?;
            Python::attach(|py| to_py(py, &status))
        })
    }

    fn updates(&self) -> FixFeedCore {
        FixFeedCore {
            feed: Arc::new(tokio::sync::Mutex::new(Some(AnyFeed::Updates(
                self.0.updates(),
            )))),
            closed: watch::Sender::new(false),
        }
    }

    #[pyo3(signature = (order, blocking))]
    fn modify(
        &self,
        py: Python<'_>,
        order: &Bound<'_, PyAny>,
        blocking: bool,
    ) -> PyResult<Py<PyAny>> {
        let order: Order = from_py(order, "order")?;
        let trade = self.0.clone();
        run(py, blocking, async move {
            trade.modify(order).await.map_err(fix_err)?;
            Python::attach(|py| Ok(py.None()))
        })
    }

    #[pyo3(signature = (blocking))]
    fn pause(&self, py: Python<'_>, blocking: bool) -> PyResult<Py<PyAny>> {
        let trade = self.0.clone();
        run(py, blocking, async move {
            trade.pause().await.map_err(fix_err)?;
            Python::attach(|py| Ok(py.None()))
        })
    }

    #[pyo3(signature = (blocking))]
    fn resume(&self, py: Python<'_>, blocking: bool) -> PyResult<Py<PyAny>> {
        let trade = self.0.clone();
        run(py, blocking, async move {
            trade.resume().await.map_err(fix_err)?;
            Python::attach(|py| Ok(py.None()))
        })
    }

    #[pyo3(signature = (blocking))]
    fn cancel(&self, py: Python<'_>, blocking: bool) -> PyResult<Py<PyAny>> {
        let trade = self.0.clone();
        run(py, blocking, async move {
            trade.cancel().await.map_err(fix_err)?;
            Python::attach(|py| Ok(py.None()))
        })
    }

    #[pyo3(signature = (blocking))]
    fn refresh(&self, py: Python<'_>, blocking: bool) -> PyResult<Py<PyAny>> {
        let trade = self.0.clone();
        run(py, blocking, async move {
            let status = trade.refresh().await.map_err(fix_err)?;
            Python::attach(|py| to_py(py, &status))
        })
    }
}
