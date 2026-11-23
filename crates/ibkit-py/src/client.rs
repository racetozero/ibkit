//! Cores of the `ibkit.connect` API over `ibkit::Client`.
//!
//! Values cross as the camelCase serde form of the Rust types; the Python
//! package `ibkit` turns them into its data classes. A `blocking` call
//! waits on the calling thread (GIL released) and stays interruptible by
//! Ctrl-C; otherwise it returns an awaitable. Unlike the ib_async cores,
//! blocking calls do not warn inside a running event loop: a sync client
//! that blocks a notebook cell is expected (like `requests`).

use crate::errors::{InvalidArgumentError, TimeoutError};
use crate::{err, from_py, to_py};
use chrono::{DateTime, Utc};
use ibkit::{
    AccountTag, AccountUpdateStream, AccountValueStream, AdvisorData, BarSize, BarStream,
    BarStreamOptions, BulletinStream, CancelOptions, Client, ConfigUpdate, Contract, DepthOptions,
    DepthStream, DisplayGroupContract, DisplayGroupStream, ExecutionFilter, ExerciseAction,
    ExerciseOptions, GenericTick, LogLevel, MarketData, ModelPositionStream, NewsTickStream, Order,
    OrderBoundStream, Period, PnlStream, PositionStream, QuoteOptions, QuoteStream,
    RealTimeBarOptions, ScanStream, ScannerSubscription, SnapshotOptions, TagValue, TickKind,
    TickOptions, TickStream, Trade, TradeUpdates, VerifyAnswer, VerifyChallenge, WhatToShow,
    WshFilter,
};
use pyo3::prelude::*;
use pyo3::types::PyList;
use pyo3_async_runtimes::tokio::{future_into_py, get_runtime};
use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::watch;

/// How long a blocking call waits before it checks for Ctrl-C.
pub(crate) const SLICE: Duration = Duration::from_millis(100);

pub(crate) fn run<F>(py: Python<'_>, blocking: bool, fut: F) -> PyResult<Py<PyAny>>
where
    F: Future<Output = PyResult<Py<PyAny>>> + Send + 'static,
{
    if !blocking {
        return Ok(future_into_py(py, fut)?.unbind());
    }
    // One future, polled in slices: a KeyboardInterrupt drops it, which
    // cancels what it waited for.
    let mut fut = std::pin::pin!(fut);
    loop {
        let slice = py.detach(|| {
            get_runtime().block_on(async { tokio::time::timeout(SLICE, fut.as_mut()).await })
        });
        if let Ok(out) = slice {
            return out;
        }
        py.check_signals()?;
    }
}

pub(crate) fn seconds(name: &str, value: f64) -> PyResult<Duration> {
    Duration::try_from_secs_f64(value).map_err(|_| {
        InvalidArgumentError::new_err(format!(
            "{name}={value} is not a duration; pass a number of seconds of 0 or more, for example {name}=5.0"
        ))
    })
}

/// A connection made by `ibkit.connect`.
#[pyclass(frozen, module = "ibkit._ibkit")]
pub struct SdkClientCore(Client);

#[pymethods]
impl SdkClientCore {
    /// `verify` is `(api_name, api_version, opaque_isv_key, sign)` where
    /// `sign(api_data, xyz_challenge)` returns `(api_data, xyz_response)`.
    #[staticmethod]
    #[pyo3(signature = (host, port, client_id, timeout, request_timeout, readonly, account, market_data, connect_options, optional_capabilities, verify, blocking))]
    fn connect(
        py: Python<'_>,
        host: &str,
        port: u16,
        client_id: i32,
        timeout: f64,
        request_timeout: Option<f64>,
        readonly: bool,
        account: &str,
        market_data: &Bound<'_, PyAny>,
        connect_options: &str,
        optional_capabilities: &str,
        verify: Option<(String, String, Option<String>, Py<PyAny>)>,
        blocking: bool,
    ) -> PyResult<Py<PyAny>> {
        let mut connect = ibkit::Connect::new(host, port)
            .client_id(client_id)
            .timeout(seconds("timeout", timeout)?)
            .request_timeout(
                request_timeout
                    .map(|t| seconds("request_timeout", t))
                    .transpose()?,
            )
            .readonly(readonly)
            .account(account)
            .market_data(from_py::<MarketData>(market_data, "market_data")?)
            .connect_options(connect_options)
            .optional_capabilities(optional_capabilities);
        // An exception of the Python signer fails the connect with its text,
        // and is the cause of the connect error.
        let failure: Arc<Mutex<Option<PyErr>>> = Arc::default();
        if let Some((api_name, api_version, isv_key, sign)) = verify {
            let failed = failure.clone();
            connect = connect.verify(
                &api_name,
                &api_version,
                isv_key.as_deref(),
                move |c: &VerifyChallenge| {
                    Python::attach(|py| {
                        sign.call1(py, (c.api_data.clone(), c.xyz_challenge.clone()))
                            .and_then(|a| a.extract::<(String, Option<String>)>(py))
                            .map(|(api_data, xyz_response)| VerifyAnswer {
                                api_data,
                                xyz_response,
                            })
                            .map_err(|e| {
                                let text = format!("the verify signer raised {e}");
                                *failed.lock().expect("verify lock") = Some(e);
                                text
                            })
                    })
                },
            );
        }
        run(py, blocking, async move {
            let client = connect.await.map_err(|e| {
                let error = err(e);
                if let Some(cause) = failure.lock().expect("verify lock").take() {
                    Python::attach(|py| error.set_cause(py, Some(cause)));
                }
                error
            })?;
            Python::attach(|py| Ok(Py::new(py, SdkClientCore(client))?.into_any()))
        })
    }

    fn is_connected(&self) -> bool {
        self.0.is_connected()
    }

    /// Close after the queued requests have gone out (at most 1 s).
    #[pyo3(signature = (blocking))]
    fn close(&self, py: Python<'_>, blocking: bool) -> PyResult<Py<PyAny>> {
        let client = self.0.clone();
        run(py, blocking, async move {
            client.close().await;
            Python::attach(|py| Ok(py.None()))
        })
    }

    fn accounts(&self) -> Vec<String> {
        self.0.accounts()
    }

    fn server_version(&self) -> i32 {
        self.0.server_version()
    }

    #[pyo3(signature = (blocking))]
    fn server_time(&self, py: Python<'_>, blocking: bool) -> PyResult<Py<PyAny>> {
        let client = self.0.clone();
        run(py, blocking, async move {
            let t = client.server_time().await.map_err(err)?;
            Python::attach(|py| to_py(py, &t))
        })
    }

    fn set_log_level(&self, level: &Bound<'_, PyAny>) -> PyResult<()> {
        let level: LogLevel = from_py(level, "level")?;
        self.0.set_log_level(level).map_err(err)
    }

    #[pyo3(signature = (blocking))]
    fn user_info(&self, py: Python<'_>, blocking: bool) -> PyResult<Py<PyAny>> {
        let client = self.0.clone();
        run(py, blocking, async move {
            let info = client.user_info().await.map_err(err)?;
            Python::attach(|py| to_py(py, &info))
        })
    }

    #[pyo3(signature = (blocking))]
    fn config(&self, py: Python<'_>, blocking: bool) -> PyResult<Py<PyAny>> {
        let client = self.0.clone();
        run(py, blocking, async move {
            let config = client.config().await.map_err(err)?;
            Python::attach(|py| to_py(py, &config))
        })
    }

    #[pyo3(signature = (update, blocking))]
    fn update_config(
        &self,
        py: Python<'_>,
        update: &Bound<'_, PyAny>,
        blocking: bool,
    ) -> PyResult<Py<PyAny>> {
        let update: ConfigUpdate = from_py(update, "the config update")?;
        let client = self.0.clone();
        run(py, blocking, async move {
            let result = client.update_config(&update).await.map_err(err)?;
            Python::attach(|py| to_py(py, &result))
        })
    }

    // ---- contracts ----------------------------------------------------------

    #[pyo3(signature = (contract, blocking))]
    fn resolve(
        &self,
        py: Python<'_>,
        contract: &Bound<'_, PyAny>,
        blocking: bool,
    ) -> PyResult<Py<PyAny>> {
        let contract: Contract = from_py(contract, "contract")?;
        let client = self.0.clone();
        run(py, blocking, async move {
            let c = client.contracts().resolve(&contract).await.map_err(err)?;
            Python::attach(|py| to_py(py, &c))
        })
    }

    #[pyo3(signature = (contract, blocking))]
    fn details(
        &self,
        py: Python<'_>,
        contract: &Bound<'_, PyAny>,
        blocking: bool,
    ) -> PyResult<Py<PyAny>> {
        let contract: Contract = from_py(contract, "contract")?;
        let client = self.0.clone();
        run(py, blocking, async move {
            let d = client.contracts().details(&contract).await.map_err(err)?;
            Python::attach(|py| to_py(py, &d))
        })
    }

    #[pyo3(signature = (pattern, blocking))]
    fn search(&self, py: Python<'_>, pattern: String, blocking: bool) -> PyResult<Py<PyAny>> {
        let client = self.0.clone();
        run(py, blocking, async move {
            let d = client.contracts().search(&pattern).await.map_err(err)?;
            Python::attach(|py| to_py(py, &d))
        })
    }

    #[pyo3(signature = (underlying, exchange, blocking))]
    fn option_chains(
        &self,
        py: Python<'_>,
        underlying: &Bound<'_, PyAny>,
        exchange: Option<String>,
        blocking: bool,
    ) -> PyResult<Py<PyAny>> {
        let underlying: Contract = from_py(underlying, "underlying")?;
        let client = self.0.clone();
        run(py, blocking, async move {
            let chains = client
                .contracts()
                .option_chains(&underlying, exchange.as_deref())
                .await
                .map_err(err)?;
            Python::attach(|py| to_py(py, &chains))
        })
    }

    #[pyo3(signature = (rule_id, blocking))]
    fn market_rule(&self, py: Python<'_>, rule_id: i32, blocking: bool) -> PyResult<Py<PyAny>> {
        let client = self.0.clone();
        run(py, blocking, async move {
            let rule = client.contracts().market_rule(rule_id).await.map_err(err)?;
            Python::attach(|py| to_py(py, &rule))
        })
    }

    #[pyo3(signature = (bbo_exchange, blocking))]
    fn smart_components(
        &self,
        py: Python<'_>,
        bbo_exchange: String,
        blocking: bool,
    ) -> PyResult<Py<PyAny>> {
        let client = self.0.clone();
        run(py, blocking, async move {
            let parts = client
                .contracts()
                .smart_components(&bbo_exchange)
                .await
                .map_err(err)?;
            Python::attach(|py| to_py(py, &parts))
        })
    }

    // ---- market data --------------------------------------------------------

    #[pyo3(signature = (contract, blocking))]
    fn quote(
        &self,
        py: Python<'_>,
        contract: &Bound<'_, PyAny>,
        blocking: bool,
    ) -> PyResult<Py<PyAny>> {
        let contract: Contract = from_py(contract, "contract")?;
        let client = self.0.clone();
        run(py, blocking, async move {
            let q = client.market().quote(&contract).await.map_err(err)?;
            Python::attach(|py| to_py(py, &q))
        })
    }

    #[pyo3(signature = (contract, regulatory, options, blocking))]
    fn quote_with(
        &self,
        py: Python<'_>,
        contract: &Bound<'_, PyAny>,
        regulatory: bool,
        options: &Bound<'_, PyAny>,
        blocking: bool,
    ) -> PyResult<Py<PyAny>> {
        let contract: Contract = from_py(contract, "contract")?;
        let options = SnapshotOptions {
            regulatory,
            options: from_py::<Vec<TagValue>>(options, "options")?,
        };
        let client = self.0.clone();
        run(py, blocking, async move {
            let q = client
                .market()
                .quote_with(&contract, &options)
                .await
                .map_err(err)?;
            Python::attach(|py| to_py(py, &q))
        })
    }

    fn stream(
        &self,
        contract: &Bound<'_, PyAny>,
        generic_ticks: &Bound<'_, PyAny>,
        generic_only: bool,
        options: &Bound<'_, PyAny>,
    ) -> PyResult<QuoteStreamCore> {
        let contract: Contract = from_py(contract, "contract")?;
        let options = QuoteOptions {
            generic_ticks: from_py::<Vec<GenericTick>>(generic_ticks, "generic_ticks")?,
            generic_only,
            options: from_py::<Vec<TagValue>>(options, "options")?,
        };
        let stream = self
            .0
            .market()
            .stream_with(&contract, &options)
            .map_err(err)?;
        Ok(QuoteStreamCore::new(stream))
    }

    fn set_data(&self, market_data: &Bound<'_, PyAny>) -> PyResult<()> {
        let market_data: MarketData = from_py(market_data, "market_data")?;
        self.0.market().set_data(market_data).map_err(err)
    }

    fn depth(
        &self,
        contract: &Bound<'_, PyAny>,
        rows: u32,
        smart: bool,
        options: &Bound<'_, PyAny>,
    ) -> PyResult<DepthStreamCore> {
        let contract: Contract = from_py(contract, "contract")?;
        let options = DepthOptions {
            rows,
            smart,
            options: from_py::<Vec<TagValue>>(options, "options")?,
        };
        let stream = self.0.market().depth(&contract, &options).map_err(err)?;
        Ok(DepthStreamCore::new(stream))
    }

    #[pyo3(signature = (blocking))]
    fn depth_exchanges(&self, py: Python<'_>, blocking: bool) -> PyResult<Py<PyAny>> {
        let client = self.0.clone();
        run(py, blocking, async move {
            let exchanges = client.market().depth_exchanges().await.map_err(err)?;
            Python::attach(|py| to_py(py, &exchanges))
        })
    }

    fn ticks(
        &self,
        contract: &Bound<'_, PyAny>,
        kind: &Bound<'_, PyAny>,
        ignore_size: bool,
        history_ticks: u32,
    ) -> PyResult<TickStreamCore> {
        let contract: Contract = from_py(contract, "contract")?;
        let kind: TickKind = from_py(kind, "kind")?;
        let options = TickOptions {
            ignore_size,
            history_ticks,
        };
        let stream = self
            .0
            .market()
            .ticks(&contract, kind, &options)
            .map_err(err)?;
        Ok(TickStreamCore::new(stream))
    }

    fn bars(
        &self,
        contract: &Bound<'_, PyAny>,
        what_to_show: &Bound<'_, PyAny>,
        use_rth: bool,
        options: &Bound<'_, PyAny>,
    ) -> PyResult<BarStreamCore> {
        let contract: Contract = from_py(contract, "contract")?;
        let options = RealTimeBarOptions {
            what_to_show: from_py(what_to_show, "what_to_show")?,
            use_rth,
            options: from_py::<Vec<TagValue>>(options, "options")?,
        };
        let stream = self.0.market().bars(&contract, &options).map_err(err)?;
        Ok(BarStreamCore::new(stream))
    }

    #[pyo3(signature = (option, option_price, underlying_price, options, blocking))]
    fn implied_volatility(
        &self,
        py: Python<'_>,
        option: &Bound<'_, PyAny>,
        option_price: f64,
        underlying_price: f64,
        options: &Bound<'_, PyAny>,
        blocking: bool,
    ) -> PyResult<Py<PyAny>> {
        let option: Contract = from_py(option, "option")?;
        let options: Vec<TagValue> = from_py(options, "options")?;
        let client = self.0.clone();
        run(py, blocking, async move {
            let greeks = client
                .market()
                .implied_volatility(&option, option_price, underlying_price, &options)
                .await
                .map_err(err)?;
            Python::attach(|py| to_py(py, &greeks))
        })
    }

    #[pyo3(signature = (option, volatility, underlying_price, options, blocking))]
    fn option_price(
        &self,
        py: Python<'_>,
        option: &Bound<'_, PyAny>,
        volatility: f64,
        underlying_price: f64,
        options: &Bound<'_, PyAny>,
        blocking: bool,
    ) -> PyResult<Py<PyAny>> {
        let option: Contract = from_py(option, "option")?;
        let options: Vec<TagValue> = from_py(options, "options")?;
        let client = self.0.clone();
        run(py, blocking, async move {
            let greeks = client
                .market()
                .option_price(&option, volatility, underlying_price, &options)
                .await
                .map_err(err)?;
            Python::attach(|py| to_py(py, &greeks))
        })
    }

    // ---- history ------------------------------------------------------------

    #[pyo3(signature = (contract, period, bar_size, what_to_show, end, use_rth, options, blocking))]
    fn history_bars(
        &self,
        py: Python<'_>,
        contract: &Bound<'_, PyAny>,
        period: &Bound<'_, PyAny>,
        bar_size: &Bound<'_, PyAny>,
        what_to_show: &Bound<'_, PyAny>,
        end: &Bound<'_, PyAny>,
        use_rth: bool,
        options: &Bound<'_, PyAny>,
        blocking: bool,
    ) -> PyResult<Py<PyAny>> {
        let request = self
            .0
            .history()
            .bars(
                &from_py(contract, "contract")?,
                from_py::<Period>(period, "period")?,
                from_py::<BarSize>(bar_size, "bar_size")?,
            )
            .what_to_show(from_py(what_to_show, "what_to_show")?)
            .end(from_py::<Option<DateTime<Utc>>>(end, "end")?)
            .use_rth(use_rth)
            .options(from_py(options, "options")?);
        run(py, blocking, async move {
            let bars = request.await.map_err(err)?;
            Python::attach(|py| to_py(py, &bars))
        })
    }

    fn history_stream(
        &self,
        contract: &Bound<'_, PyAny>,
        period: &Bound<'_, PyAny>,
        bar_size: &Bound<'_, PyAny>,
        what_to_show: &Bound<'_, PyAny>,
        use_rth: bool,
        options: &Bound<'_, PyAny>,
    ) -> PyResult<BarStreamCore> {
        let options = BarStreamOptions {
            what_to_show: from_py(what_to_show, "what_to_show")?,
            use_rth,
            options: from_py::<Vec<TagValue>>(options, "options")?,
        };
        let stream = self
            .0
            .history()
            .stream(
                &from_py(contract, "contract")?,
                from_py::<Period>(period, "period")?,
                from_py::<BarSize>(bar_size, "bar_size")?,
                &options,
            )
            .map_err(err)?;
        Ok(BarStreamCore::new(stream))
    }

    #[pyo3(signature = (contract, period, end, use_rth, blocking))]
    fn schedule(
        &self,
        py: Python<'_>,
        contract: &Bound<'_, PyAny>,
        period: &Bound<'_, PyAny>,
        end: &Bound<'_, PyAny>,
        use_rth: bool,
        blocking: bool,
    ) -> PyResult<Py<PyAny>> {
        let request = self
            .0
            .history()
            .schedule(
                &from_py(contract, "contract")?,
                from_py::<Period>(period, "period")?,
            )
            .end(from_py::<Option<DateTime<Utc>>>(end, "end")?)
            .use_rth(use_rth);
        run(py, blocking, async move {
            let schedule = request.await.map_err(err)?;
            Python::attach(|py| to_py(py, &schedule))
        })
    }

    #[pyo3(signature = (contract, what_to_show, start, end, count, use_rth, ignore_size, options, blocking))]
    fn history_ticks(
        &self,
        py: Python<'_>,
        contract: &Bound<'_, PyAny>,
        what_to_show: &Bound<'_, PyAny>,
        start: &Bound<'_, PyAny>,
        end: &Bound<'_, PyAny>,
        count: u32,
        use_rth: bool,
        ignore_size: bool,
        options: &Bound<'_, PyAny>,
        blocking: bool,
    ) -> PyResult<Py<PyAny>> {
        let request = self
            .0
            .history()
            .ticks(
                &from_py(contract, "contract")?,
                from_py(what_to_show, "what_to_show")?,
            )
            .start(from_py::<Option<DateTime<Utc>>>(start, "start")?)
            .end(from_py::<Option<DateTime<Utc>>>(end, "end")?)
            .count(count)
            .use_rth(use_rth)
            .ignore_size(ignore_size)
            .options(from_py(options, "options")?);
        run(py, blocking, async move {
            let ticks = request.await.map_err(err)?;
            Python::attach(|py| to_py(py, &ticks))
        })
    }

    #[pyo3(signature = (contract, what_to_show, use_rth, blocking))]
    fn earliest(
        &self,
        py: Python<'_>,
        contract: &Bound<'_, PyAny>,
        what_to_show: &Bound<'_, PyAny>,
        use_rth: bool,
        blocking: bool,
    ) -> PyResult<Py<PyAny>> {
        let contract: Contract = from_py(contract, "contract")?;
        let what: WhatToShow = from_py(what_to_show, "what_to_show")?;
        let client = self.0.clone();
        run(py, blocking, async move {
            let t = client
                .history()
                .earliest(&contract, what, use_rth)
                .await
                .map_err(err)?;
            Python::attach(|py| to_py(py, &t))
        })
    }

    #[pyo3(signature = (contract, period, use_rth, blocking))]
    fn histogram(
        &self,
        py: Python<'_>,
        contract: &Bound<'_, PyAny>,
        period: &Bound<'_, PyAny>,
        use_rth: bool,
        blocking: bool,
    ) -> PyResult<Py<PyAny>> {
        let contract: Contract = from_py(contract, "contract")?;
        let period: Period = from_py(period, "period")?;
        let client = self.0.clone();
        run(py, blocking, async move {
            let h = client
                .history()
                .histogram(&contract, period, use_rth)
                .await
                .map_err(err)?;
            Python::attach(|py| to_py(py, &h))
        })
    }

    // ---- orders -------------------------------------------------------------

    fn place(
        &self,
        contract: &Bound<'_, PyAny>,
        order: &Bound<'_, PyAny>,
    ) -> PyResult<SdkTradeCore> {
        let contract: Contract = from_py(contract, "contract")?;
        let order: Order = from_py(order, "order")?;
        let trade = self.0.orders().place(&contract, order).map_err(err)?;
        Ok(SdkTradeCore(trade))
    }

    fn open_trades(&self) -> Vec<SdkTradeCore> {
        self.0
            .orders()
            .open()
            .into_iter()
            .map(SdkTradeCore)
            .collect()
    }

    fn cancel_all(&self) -> PyResult<()> {
        self.0.orders().cancel_all().map_err(err)
    }

    fn cancel_all_with(&self, options: &Bound<'_, PyAny>) -> PyResult<()> {
        let options: CancelOptions = from_py(options, "the cancel options")?;
        self.0.orders().cancel_all_with(&options).map_err(err)
    }

    fn order_bound(&self) -> OrderBoundStreamCore {
        OrderBoundStreamCore::new(self.0.orders().bound())
    }

    #[pyo3(signature = (blocking))]
    fn all_open(&self, py: Python<'_>, blocking: bool) -> PyResult<Py<PyAny>> {
        let client = self.0.clone();
        run(py, blocking, async move {
            let trades = client.orders().all_open().await.map_err(err)?;
            Python::attach(|py| {
                let cores = trades
                    .into_iter()
                    .map(|t| Py::new(py, SdkTradeCore(t)))
                    .collect::<PyResult<Vec<_>>>()?;
                Ok(PyList::new(py, cores)?.into_any().unbind())
            })
        })
    }

    fn bind_manual_orders(&self, bind: bool) -> PyResult<()> {
        self.0.orders().bind_manual_orders(bind).map_err(err)
    }

    #[pyo3(signature = (api_only, blocking))]
    fn completed(&self, py: Python<'_>, api_only: bool, blocking: bool) -> PyResult<Py<PyAny>> {
        let client = self.0.clone();
        run(py, blocking, async move {
            let orders = client.orders().completed(api_only).await.map_err(err)?;
            Python::attach(|py| to_py(py, &orders))
        })
    }

    #[pyo3(signature = (filter, blocking))]
    fn executions(
        &self,
        py: Python<'_>,
        filter: &Bound<'_, PyAny>,
        blocking: bool,
    ) -> PyResult<Py<PyAny>> {
        let filter: ExecutionFilter = from_py(filter, "the execution filter")?;
        let client = self.0.clone();
        run(py, blocking, async move {
            let fills = client.orders().executions(&filter).await.map_err(err)?;
            Python::attach(|py| to_py(py, &fills))
        })
    }

    fn exercise(
        &self,
        contract: &Bound<'_, PyAny>,
        action: &Bound<'_, PyAny>,
        quantity: i32,
        options: &Bound<'_, PyAny>,
    ) -> PyResult<()> {
        let contract: Contract = from_py(contract, "contract")?;
        let action: ExerciseAction = from_py(action, "action")?;
        let options: ExerciseOptions = from_py(options, "the exercise options")?;
        self.0
            .orders()
            .exercise(&contract, action, quantity, &options)
            .map_err(err)
    }

    #[pyo3(signature = (blocking))]
    fn soft_dollar_tiers(&self, py: Python<'_>, blocking: bool) -> PyResult<Py<PyAny>> {
        let client = self.0.clone();
        run(py, blocking, async move {
            let tiers = client.orders().soft_dollar_tiers().await.map_err(err)?;
            Python::attach(|py| to_py(py, &tiers))
        })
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
                .preview(&contract, &order)
                .await
                .map_err(err)?;
            Python::attach(|py| to_py(py, &preview))
        })
    }

    // ---- account ------------------------------------------------------------

    #[pyo3(signature = (group, tags, blocking))]
    fn summary(
        &self,
        py: Python<'_>,
        group: Option<String>,
        tags: &Bound<'_, PyAny>,
        blocking: bool,
    ) -> PyResult<Py<PyAny>> {
        let tags: Vec<AccountTag> = from_py(tags, "tags")?;
        let client = self.0.clone();
        run(py, blocking, async move {
            let values = client
                .account()
                .summary(group.as_deref(), &tags)
                .await
                .map_err(err)?;
            Python::attach(|py| to_py(py, &values))
        })
    }

    #[pyo3(signature = (account, blocking))]
    fn account_values(
        &self,
        py: Python<'_>,
        account: String,
        blocking: bool,
    ) -> PyResult<Py<PyAny>> {
        let client = self.0.clone();
        run(py, blocking, async move {
            let snapshot = client.account().values(&account).await.map_err(err)?;
            Python::attach(|py| to_py(py, &snapshot))
        })
    }

    #[pyo3(signature = (account, model_code, ledger_and_nlv, blocking))]
    fn model_values(
        &self,
        py: Python<'_>,
        account: String,
        model_code: String,
        ledger_and_nlv: bool,
        blocking: bool,
    ) -> PyResult<Py<PyAny>> {
        let client = self.0.clone();
        run(py, blocking, async move {
            let values = client
                .account()
                .model_values(&account, &model_code, ledger_and_nlv)
                .await
                .map_err(err)?;
            Python::attach(|py| to_py(py, &values))
        })
    }

    #[pyo3(signature = (blocking))]
    fn positions(&self, py: Python<'_>, blocking: bool) -> PyResult<Py<PyAny>> {
        let client = self.0.clone();
        run(py, blocking, async move {
            let positions = client.account().positions().await.map_err(err)?;
            Python::attach(|py| to_py(py, &positions))
        })
    }

    #[pyo3(signature = (account, model_code, blocking))]
    fn model_positions(
        &self,
        py: Python<'_>,
        account: String,
        model_code: String,
        blocking: bool,
    ) -> PyResult<Py<PyAny>> {
        let client = self.0.clone();
        run(py, blocking, async move {
            let positions = client
                .account()
                .model_positions(&account, &model_code)
                .await
                .map_err(err)?;
            Python::attach(|py| to_py(py, &positions))
        })
    }

    fn pnl(&self, account: &str, model_code: &str) -> PyResult<PnlStreamCore> {
        let stream = self.0.account().pnl(account, model_code).map_err(err)?;
        Ok(PnlStreamCore::new(stream))
    }

    fn position_pnl(
        &self,
        account: &str,
        model_code: &str,
        con_id: i32,
    ) -> PyResult<PnlStreamCore> {
        let stream = self
            .0
            .account()
            .position_pnl(account, model_code, con_id)
            .map_err(err)?;
        Ok(PnlStreamCore::new(stream))
    }

    fn summary_stream(
        &self,
        group: Option<String>,
        tags: &Bound<'_, PyAny>,
    ) -> PyResult<AccountValueStreamCore> {
        let tags: Vec<AccountTag> = from_py(tags, "tags")?;
        let stream = self
            .0
            .account()
            .summary_stream(group.as_deref(), &tags)
            .map_err(err)?;
        Ok(AccountValueStreamCore::new(stream))
    }

    fn model_values_stream(
        &self,
        account: &str,
        model_code: &str,
        ledger_and_nlv: bool,
    ) -> PyResult<AccountValueStreamCore> {
        let stream = self
            .0
            .account()
            .model_values_stream(account, model_code, ledger_and_nlv)
            .map_err(err)?;
        Ok(AccountValueStreamCore::new(stream))
    }

    fn account_updates(&self, account: &str) -> PyResult<AccountUpdateStreamCore> {
        let stream = self.0.account().updates(account).map_err(err)?;
        Ok(AccountUpdateStreamCore::new(stream))
    }

    fn positions_stream(&self) -> PyResult<PositionStreamCore> {
        let stream = self.0.account().positions_stream().map_err(err)?;
        Ok(PositionStreamCore::new(stream))
    }

    fn model_positions_stream(
        &self,
        account: &str,
        model_code: &str,
    ) -> PyResult<ModelPositionStreamCore> {
        let stream = self
            .0
            .account()
            .model_positions_stream(account, model_code)
            .map_err(err)?;
        Ok(ModelPositionStreamCore::new(stream))
    }

    #[pyo3(signature = (blocking))]
    fn family_codes(&self, py: Python<'_>, blocking: bool) -> PyResult<Py<PyAny>> {
        let client = self.0.clone();
        run(py, blocking, async move {
            let codes = client.account().family_codes().await.map_err(err)?;
            Python::attach(|py| to_py(py, &codes))
        })
    }

    // ---- advisor, scanner, news, WSH, display groups ------------------------

    #[pyo3(signature = (data, blocking))]
    fn advisor_read(
        &self,
        py: Python<'_>,
        data: &Bound<'_, PyAny>,
        blocking: bool,
    ) -> PyResult<Py<PyAny>> {
        let data: AdvisorData = from_py(data, "data")?;
        let client = self.0.clone();
        run(py, blocking, async move {
            let xml = client.advisor().read(data).await.map_err(err)?;
            Python::attach(|py| to_py(py, &xml))
        })
    }

    #[pyo3(signature = (data, xml, blocking))]
    fn advisor_replace(
        &self,
        py: Python<'_>,
        data: &Bound<'_, PyAny>,
        xml: String,
        blocking: bool,
    ) -> PyResult<Py<PyAny>> {
        let data: AdvisorData = from_py(data, "data")?;
        let client = self.0.clone();
        run(py, blocking, async move {
            let text = client.advisor().replace(data, &xml).await.map_err(err)?;
            Python::attach(|py| to_py(py, &text))
        })
    }

    #[pyo3(signature = (blocking))]
    fn scanner_parameters(&self, py: Python<'_>, blocking: bool) -> PyResult<Py<PyAny>> {
        let client = self.0.clone();
        run(py, blocking, async move {
            let xml = client.scanner().parameters().await.map_err(err)?;
            Python::attach(|py| to_py(py, &xml))
        })
    }

    #[pyo3(signature = (subscription, blocking))]
    fn scan(
        &self,
        py: Python<'_>,
        subscription: &Bound<'_, PyAny>,
        blocking: bool,
    ) -> PyResult<Py<PyAny>> {
        let subscription: ScannerSubscription = from_py(subscription, "the scanner subscription")?;
        let client = self.0.clone();
        run(py, blocking, async move {
            let rows = client.scanner().scan(&subscription).await.map_err(err)?;
            Python::attach(|py| to_py(py, &rows))
        })
    }

    fn scan_stream(&self, subscription: &Bound<'_, PyAny>) -> PyResult<ScanStreamCore> {
        let subscription: ScannerSubscription = from_py(subscription, "the scanner subscription")?;
        let stream = self.0.scanner().stream(&subscription).map_err(err)?;
        Ok(ScanStreamCore::new(stream))
    }

    #[pyo3(signature = (blocking))]
    fn news_providers(&self, py: Python<'_>, blocking: bool) -> PyResult<Py<PyAny>> {
        let client = self.0.clone();
        run(py, blocking, async move {
            let providers = client.news().providers().await.map_err(err)?;
            Python::attach(|py| to_py(py, &providers))
        })
    }

    #[pyo3(signature = (provider, article_id, options, blocking))]
    fn news_article(
        &self,
        py: Python<'_>,
        provider: String,
        article_id: String,
        options: &Bound<'_, PyAny>,
        blocking: bool,
    ) -> PyResult<Py<PyAny>> {
        let options: Vec<TagValue> = from_py(options, "options")?;
        let client = self.0.clone();
        run(py, blocking, async move {
            let article = client
                .news()
                .article(&provider, &article_id, &options)
                .await
                .map_err(err)?;
            Python::attach(|py| to_py(py, &article))
        })
    }

    #[pyo3(signature = (con_id, providers, start, end, max, options, blocking))]
    fn headlines(
        &self,
        py: Python<'_>,
        con_id: i32,
        providers: Vec<String>,
        start: &Bound<'_, PyAny>,
        end: &Bound<'_, PyAny>,
        max: i32,
        options: &Bound<'_, PyAny>,
        blocking: bool,
    ) -> PyResult<Py<PyAny>> {
        let start: Option<DateTime<Utc>> = from_py(start, "start")?;
        let end: Option<DateTime<Utc>> = from_py(end, "end")?;
        let options: Vec<TagValue> = from_py(options, "options")?;
        let client = self.0.clone();
        run(py, blocking, async move {
            let providers: Vec<&str> = providers.iter().map(String::as_str).collect();
            let headlines = client
                .news()
                .headlines(con_id, &providers, start, end, max, &options)
                .await
                .map_err(err)?;
            Python::attach(|py| to_py(py, &headlines))
        })
    }

    fn news_ticks(
        &self,
        contract: &Bound<'_, PyAny>,
        provider: Option<String>,
    ) -> PyResult<NewsTickStreamCore> {
        let contract: Contract = from_py(contract, "contract")?;
        let stream = self
            .0
            .news()
            .ticks(&contract, provider.as_deref())
            .map_err(err)?;
        Ok(NewsTickStreamCore::new(stream))
    }

    fn bulletins(&self, all: bool) -> PyResult<BulletinStreamCore> {
        let stream = self.0.news().bulletins(all).map_err(err)?;
        Ok(BulletinStreamCore::new(stream))
    }

    #[pyo3(signature = (blocking))]
    fn wsh_meta(&self, py: Python<'_>, blocking: bool) -> PyResult<Py<PyAny>> {
        let client = self.0.clone();
        run(py, blocking, async move {
            let meta = client.wsh().meta().await.map_err(err)?;
            Python::attach(|py| to_py(py, &meta))
        })
    }

    #[pyo3(signature = (filter, blocking))]
    fn wsh_events(
        &self,
        py: Python<'_>,
        filter: &Bound<'_, PyAny>,
        blocking: bool,
    ) -> PyResult<Py<PyAny>> {
        let filter: WshFilter = from_py(filter, "the WSH filter")?;
        let client = self.0.clone();
        run(py, blocking, async move {
            let events = client.wsh().events(&filter).await.map_err(err)?;
            Python::attach(|py| to_py(py, &events))
        })
    }

    #[pyo3(signature = (blocking))]
    fn display_groups(&self, py: Python<'_>, blocking: bool) -> PyResult<Py<PyAny>> {
        let client = self.0.clone();
        run(py, blocking, async move {
            let ids = client.display_groups().list().await.map_err(err)?;
            Python::attach(|py| to_py(py, &ids))
        })
    }

    /// The stream of the group's contract and the handle that updates it.
    fn subscribe_display_group(
        &self,
        group_id: i32,
    ) -> PyResult<(DisplayGroupStreamCore, DisplayGroupHandleCore)> {
        let stream = self.0.display_groups().subscribe(group_id).map_err(err)?;
        let handle = DisplayGroupHandleCore(stream.handle());
        Ok((DisplayGroupStreamCore::new(stream), handle))
    }
}

/// A pyclass over a Rust stream with `async next(&mut self) ->
/// Option<Result<Item>>` and `close(&mut self)`. `next` holds the stream's
/// lock while it waits; `close` makes a pending `next` end and release it.
/// With `latest`, the class has `latest()`: the stream's value when the
/// lock is free, else the value after the last `next`.
macro_rules! stream_core {
    ($core:ident, $stream:ty, $item:ty) => {
        stream_core!(@impl $core, $stream, $item, (), |_: &$stream| (),);
    };
    ($core:ident, $stream:ty, $item:ty, latest: $snapshot:ty = $latest:expr) => {
        stream_core!(@impl $core, $stream, $item, $snapshot, $latest, latest);
    };
    (@impl $core:ident, $stream:ty, $item:ty, $snapshot:ty, $latest:expr, $($method:ident)?) => {
        #[doc = concat!("See `ibkit::", stringify!($stream), "`.")]
        #[pyclass(frozen, module = "ibkit._ibkit")]
        pub struct $core {
            stream: Arc<tokio::sync::Mutex<$stream>>,
            /// `latest` of the stream after the last `next`.
            last: Arc<Mutex<$snapshot>>,
            closed: watch::Sender<bool>,
        }

        impl $core {
            fn new(stream: $stream) -> Self {
                let initial: $snapshot = ($latest)(&stream);
                Self {
                    stream: Arc::new(tokio::sync::Mutex::new(stream)),
                    last: Arc::new(Mutex::new(initial)),
                    closed: watch::Sender::new(false),
                }
            }
        }

        #[pymethods]
        impl $core {
            /// The next item; `None` once the stream is closed.
            #[pyo3(signature = (blocking))]
            fn next(&self, py: Python<'_>, blocking: bool) -> PyResult<Py<PyAny>> {
                let stream = self.stream.clone();
                let last = self.last.clone();
                let mut closed = self.closed.subscribe();
                run(py, blocking, async move {
                    let item = {
                        let mut stream = stream.lock().await;
                        let item = tokio::select! {
                            item = stream.next() => item,
                            _ = closed.wait_for(|closed| *closed) => {
                                stream.close();
                                None
                            }
                        };
                        *last.lock().expect("stream lock") = ($latest)(&*stream);
                        item
                    };
                    let item = item.transpose().map_err(err)?;
                    Python::attach(|py| to_py(py, &item))
                })
            }

            /// Cancel the subscription. A pending `next` returns `None`.
            fn close(&self, py: Python<'_>) {
                // A pending `next` sees `closed`, cancels and releases the
                // lock at once; the lock then shows that the subscription is
                // cancelled.
                self.closed.send_replace(true);
                py.detach(|| self.stream.blocking_lock().close());
            }

            $(
                fn $method(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
                    let value: $snapshot = match self.stream.try_lock() {
                        Ok(stream) => ($latest)(&*stream),
                        Err(_) => self.last.lock().expect("stream lock").clone(),
                    };
                    to_py(py, &value)
                }
            )?
        }
    };
}

stream_core!(
    QuoteStreamCore,
    QuoteStream,
    ibkit::Quote,
    latest: ibkit::Quote = |s: &QuoteStream| s.latest()
);
stream_core!(
    DepthStreamCore,
    DepthStream,
    ibkit::OrderBook,
    latest: ibkit::OrderBook = |s: &DepthStream| s.latest().clone()
);
stream_core!(
    PnlStreamCore,
    PnlStream,
    ibkit::Pnl,
    latest: ibkit::Pnl = |s: &PnlStream| s.latest()
);
stream_core!(
    AccountUpdateStreamCore,
    AccountUpdateStream,
    ibkit::AccountUpdate,
    latest: ibkit::AccountSnapshot = |s: &AccountUpdateStream| s.latest()
);
stream_core!(
    PositionStreamCore,
    PositionStream,
    ibkit::Position,
    latest: Vec<ibkit::Position> = |s: &PositionStream| s.latest()
);
stream_core!(
    AccountValueStreamCore,
    AccountValueStream,
    ibkit::AccountValue
);
stream_core!(
    ModelPositionStreamCore,
    ModelPositionStream,
    ibkit::Position
);
stream_core!(NewsTickStreamCore, NewsTickStream, ibkit::NewsHeadline);
stream_core!(OrderBoundStreamCore, OrderBoundStream, ibkit::OrderBound);
stream_core!(TickStreamCore, TickStream, ibkit::Tick);
stream_core!(BarStreamCore, BarStream, ibkit::Bar);
stream_core!(ScanStreamCore, ScanStream, Vec<ibkit::ScanResult>);
stream_core!(BulletinStreamCore, BulletinStream, ibkit::Bulletin);

stream_core!(
    DisplayGroupStreamCore,
    DisplayGroupStream,
    ibkit::DisplayGroupContract
);

/// See `ibkit::DisplayGroupHandle`: it sets the group's contract while a
/// reader waits on the stream.
#[pyclass(frozen, module = "ibkit._ibkit")]
pub struct DisplayGroupHandleCore(ibkit::DisplayGroupHandle);

#[pymethods]
impl DisplayGroupHandleCore {
    fn update(&self, contract: &Bound<'_, PyAny>) -> PyResult<()> {
        let contract: DisplayGroupContract = from_py(contract, "contract")?;
        self.0.update(&contract).map_err(err)
    }
}

/// A placed order; see `ibkit::Trade`.
#[pyclass(frozen, module = "ibkit._ibkit")]
pub struct SdkTradeCore(Trade);

#[pymethods]
impl SdkTradeCore {
    fn order_id(&self) -> i32 {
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

    fn order_state(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        to_py(py, &self.0.order_state())
    }

    fn last_fill_price(&self) -> Option<f64> {
        self.0.last_fill_price()
    }

    fn why_held(&self) -> Option<String> {
        self.0.why_held()
    }

    fn market_cap_price(&self) -> Option<f64> {
        self.0.market_cap_price()
    }

    fn advanced_reject(&self) -> Option<String> {
        self.0.advanced_reject()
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
                            trade.order_id(),
                            limit.as_secs_f64(),
                            trade.status(),
                        ))
                    })?,
            };
            let status = done.map_err(err)?;
            Python::attach(|py| to_py(py, &status))
        })
    }

    fn updates(&self) -> TradeUpdatesCore {
        TradeUpdatesCore(Arc::new(tokio::sync::Mutex::new(self.0.updates())))
    }

    /// Send the order again with `changes` (camelCase wire fields) applied
    /// to the order as last sent; a null change sets TWS's default. The
    /// other fields stay as Rust has them.
    fn modify(&self, changes: &Bound<'_, PyAny>) -> PyResult<()> {
        let changes: serde_json::Map<String, serde_json::Value> =
            from_py(changes, "the order changes")?;
        let to_json = |o: Order| {
            serde_json::to_value(o).map_err(|e| InvalidArgumentError::new_err(e.to_string()))
        };
        let defaults = to_json(Order::default())?;
        let mut order = to_json(self.0.order())?;
        if let Some(fields) = order.as_object_mut() {
            for (key, value) in changes {
                let value = if value.is_null() {
                    defaults[key.as_str()].clone()
                } else {
                    value
                };
                fields.insert(key, value);
            }
        }
        let order: Order = serde_json::from_value(order).map_err(|e| {
            InvalidArgumentError::new_err(format!(
                "the order changes are not valid: {e}. Pass values of the types of the ibkit.Order fields, for example trade.modify(quantity=200, limit_price=149.5)"
            ))
        })?;
        self.0.modify(order).map_err(err)
    }

    fn cancel(&self) -> PyResult<()> {
        self.0.cancel().map_err(err)
    }

    fn cancel_with(&self, options: &Bound<'_, PyAny>) -> PyResult<()> {
        let options: CancelOptions = from_py(options, "the cancel options")?;
        self.0.cancel_with(&options).map_err(err)
    }
}

/// See `ibkit::TradeUpdates`.
#[pyclass(frozen, module = "ibkit._ibkit")]
pub struct TradeUpdatesCore(Arc<tokio::sync::Mutex<TradeUpdates>>);

#[pymethods]
impl TradeUpdatesCore {
    /// The next update; `None` after the order is done.
    #[pyo3(signature = (blocking))]
    fn next(&self, py: Python<'_>, blocking: bool) -> PyResult<Py<PyAny>> {
        let updates = self.0.clone();
        run(py, blocking, async move {
            let update = updates.lock().await.next().await;
            Python::attach(|py| to_py(py, &update))
        })
    }
}
