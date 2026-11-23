//! Requests whose answers carry their req id: the messages of one request,
//! in order, and the cancel when the caller stops early.

use crate::ib::{Error, IB, Result};
use crate::state::RequestError;
use ibkit_tws::Incoming;
use tokio::sync::mpsc;

pub(crate) type TwsCall =
    Box<dyn Fn(&ibkit_tws::Client, i32) -> std::result::Result<(), ibkit_tws::Error> + Send + Sync>;

/// The messages that TWS sends for one req id. Dropping it while TWS may
/// still send (a timeout, a dropped future, a closed stream) sends the
/// cancel.
pub(crate) struct Route {
    pub ib: IB,
    pub req_id: i32,
    rx: mpsc::UnboundedReceiver<Incoming>,
    request: TwsCall,
    cancel: Option<TwsCall>,
    open: bool,
}

impl std::fmt::Debug for Route {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Route")
            .field("req_id", &self.req_id)
            .field("open", &self.open)
            .finish()
    }
}

impl Route {
    /// Send `request` with a new req id and read what TWS sends for it.
    pub fn open(
        ib: &IB,
        request: impl Fn(&ibkit_tws::Client, i32) -> std::result::Result<(), ibkit_tws::Error>
        + Send
        + Sync
        + 'static,
        cancel: Option<TwsCall>,
    ) -> Result<Route> {
        let req_id = ib.client().next_req_id();
        // Route before sending, so no answer is missed.
        let rx = ib.route(req_id);
        let mut route = Route {
            ib: ib.clone(),
            req_id,
            rx,
            request: Box::new(request),
            cancel,
            open: false,
        };
        (route.request)(ib.client(), req_id)?;
        route.open = true;
        Ok(route)
    }

    /// The next message. A TWS error that is not a warning ends the route
    /// with `Err`, and so does a closed connection; then `None`.
    pub async fn next(&mut self, what: &'static str) -> Option<Result<Incoming>> {
        while self.open {
            let msg = self.rx.recv().await;
            if let Some(m) = self.check(msg, what) {
                return Some(m);
            }
        }
        None
    }

    /// The next message if one has arrived, without waiting.
    pub fn try_next(&mut self, what: &'static str) -> Option<Result<Incoming>> {
        while self.open {
            let msg = match self.rx.try_recv() {
                Ok(m) => Some(m),
                Err(mpsc::error::TryRecvError::Empty) => return None,
                Err(mpsc::error::TryRecvError::Disconnected) => None,
            };
            if let Some(m) = self.check(msg, what) {
                return Some(m);
            }
        }
        None
    }

    fn check(&mut self, msg: Option<Incoming>, what: &'static str) -> Option<Result<Incoming>> {
        let Some(msg) = msg else {
            self.open = false;
            return Some(Err(Error::Disconnected(what)));
        };
        let Incoming::Error(e) = msg else {
            return Some(Ok(msg));
        };
        match e.code {
            // The engine logs warnings.
            code if !super::ends_request(code) => None,
            // TWS reset the order book; the depth stream clears it.
            317 => Some(Ok(Incoming::Error(e))),
            // After a bust event TWS stops a bar subscription and asks to
            // subscribe again, under the same req id.
            10225 => {
                let c = self.ib.client();
                let again = self
                    .cancel
                    .as_ref()
                    .map_or(Ok(()), |cancel| cancel(c, self.req_id))
                    .and_then(|()| (self.request)(c, self.req_id));
                match again {
                    Ok(()) => None,
                    Err(err) => {
                        self.finish();
                        Some(Err(err.into()))
                    }
                }
            }
            code => {
                self.finish();
                Some(Err(Error::Request(RequestError {
                    req_id: e.req_id,
                    code,
                    message: e.message,
                })))
            }
        }
    }

    /// Read messages until `step` gives the answer, within the request
    /// timeout. TWS sends nothing more for the req id after the answer.
    pub async fn answer<T>(
        mut self,
        what: &'static str,
        mut step: impl FnMut(Incoming) -> Option<T>,
    ) -> Result<T> {
        let timeout = self.ib.request_timeout();
        let read = async {
            while let Some(msg) = self.next(what).await {
                if let Some(answer) = step(msg?) {
                    self.finish();
                    return Ok(answer);
                }
            }
            Err(Error::Disconnected(what))
        };
        match timeout {
            Some(t) => tokio::time::timeout(t, read)
                .await
                .map_err(|_| Error::Timeout { what, timeout: t })?,
            None => read.await,
        }
    }

    /// TWS has ended the request: stop reading, without a cancel.
    pub fn finish(&mut self) {
        self.open = false;
        self.ib.unroute(self.req_id);
    }

    /// Stop reading and send the cancel when TWS may still send.
    pub fn close(&mut self) {
        self.ib.unroute(self.req_id);
        if !std::mem::take(&mut self.open) || !self.ib.is_connected() {
            return;
        }
        let Some(cancel) = &self.cancel else { return };
        match cancel(self.ib.client(), self.req_id) {
            Ok(()) => {}
            // cancelContractData and cancelHistoricalTicks need server
            // version 215; older servers have no cancel for these.
            Err(ibkit_tws::Error::Unsupported(e)) => tracing::debug!(error = %e, "no cancel sent"),
            Err(e) => tracing::warn!(error = %e, req_id = self.req_id, "sending the cancel failed"),
        }
    }
}

impl Drop for Route {
    fn drop(&mut self) {
        self.close();
    }
}

/// `IntoFuture` for a request builder that has `async fn run(self) -> Result<$out>`.
macro_rules! into_future {
    ($ty:ty => $out:ty) => {
        impl std::future::IntoFuture for $ty {
            type Output = crate::ib::Result<$out>;
            type IntoFuture =
                std::pin::Pin<Box<dyn std::future::Future<Output = Self::Output> + Send>>;

            fn into_future(self) -> Self::IntoFuture {
                Box::pin(self.run())
            }
        }
    };
}
pub(crate) use into_future;
