//! One stream core behind every napi stream class of the client APIs.
//!
//! A stream's `next` holds the stream's lock while it waits. `close` sets
//! `closed`, which the pending `next` selects on; that `next` then drops
//! the Rust stream (which cancels its subscription) and releases the lock,
//! without the JavaScript thread.

use napi::Result;
use serde_json::Value;
use std::future::Future;
use tokio::sync::{Mutex, watch};

/// A Rust stream whose items cross as JSON.
pub(crate) trait Source: Send + 'static {
    /// The next item; `None` once the stream has ended.
    fn pull(&mut self) -> impl Future<Output = Option<Result<Value>>> + Send;

    /// The state now, for a stream with a `latest`.
    fn snapshot(&self) -> Value {
        Value::Null
    }
}

pub(crate) struct Stream<S> {
    /// `None` once closed or ended; dropping the source cancels it.
    source: Mutex<Option<S>>,
    closed: watch::Sender<bool>,
    /// The state after the last item, for `latest` while a `next` holds
    /// the lock.
    last: parking_lot::Mutex<Value>,
}

impl<S: Source> Stream<S> {
    pub(crate) fn new(source: S) -> Self {
        Stream {
            last: parking_lot::Mutex::new(source.snapshot()),
            source: Mutex::new(Some(source)),
            closed: watch::Sender::new(false),
        }
    }

    /// The next item, or `null` once the stream is closed or ended.
    pub(crate) async fn next(&self) -> Result<Value> {
        let mut closed = self.closed.subscribe();
        let mut slot = self.source.lock().await;
        let Some(source) = slot.as_mut() else {
            return Ok(Value::Null);
        };
        let item = tokio::select! {
            item = source.pull() => item,
            _ = closed.wait_for(|closed| *closed) => None,
        };
        *self.last.lock() = source.snapshot();
        if item.is_none() || *self.closed.borrow() {
            *slot = None;
        }
        item.unwrap_or(Ok(Value::Null))
    }

    /// End the stream before returning, so the same subscription can be
    /// opened again at once. A pending `next` resolves with `null`.
    pub(crate) fn close(&self) {
        self.closed.send_replace(true);
        if let Some(source) = self.source.blocking_lock().take() {
            *self.last.lock() = source.snapshot();
        }
    }

    pub(crate) fn latest(&self) -> Value {
        if let Ok(slot) = self.source.try_lock()
            && let Some(source) = slot.as_ref()
        {
            *self.last.lock() = source.snapshot();
        }
        self.last.lock().clone()
    }
}

/// A napi class over a [`Stream`]: `next` and `close`, and `latest` when
/// named.
macro_rules! stream_class {
    ($(#[$doc:meta])* $name:ident($source:ty) $(, $latest:ident)?) => {
        $(#[$doc])*
        #[napi_derive::napi]
        pub struct $name($crate::stream::Stream<$source>);

        #[napi_derive::napi]
        impl $name {
            /// The next item, or `null` once the stream is closed or ended.
            #[napi]
            pub async fn next(&self) -> napi::Result<serde_json::Value> {
                self.0.next().await
            }

            /// End the stream; a pending `next` resolves with `null`.
            #[napi]
            pub fn close(&self) {
                self.0.close()
            }

            $(
                /// The state now, without waiting.
                #[napi]
                pub fn $latest(&self) -> serde_json::Value {
                    self.0.latest()
                }
            )?
        }
    };
}
pub(crate) use stream_class;

/// [`Source`] for a stream whose `next` gives `Option<Result<T, E>>`;
/// `|s| expr` gives its `latest`.
macro_rules! source {
    ($ty:ty, $err:path $(, |$s:ident| $snapshot:expr)?) => {
        impl $crate::stream::Source for $ty {
            async fn pull(&mut self) -> Option<napi::Result<serde_json::Value>> {
                Some(self.next().await?.map_err($err).and_then(|item| $crate::to_json(&item)))
            }

            $(
                fn snapshot(&self) -> serde_json::Value {
                    let $s = self;
                    serde_json::to_value($snapshot).unwrap_or_default()
                }
            )?
        }
    };
}
pub(crate) use source;
