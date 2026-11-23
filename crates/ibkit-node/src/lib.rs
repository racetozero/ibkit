//! Node.js and Bun bindings for ibkit.
//!
//! Like the Python extension, this addon exposes "cores": thin handles over
//! the Rust objects. The TypeScript package in `ts/` builds the typed API on
//! top of them. Requests without a handle result go through one `request`
//! (or `call`) entry per object: the method name and a JSON argument array.
//! The typed wrapper is the public surface, so one dispatch table per object
//! replaces a hand-written binding per method.
//!
//! Errors carry their kind as a prefix that the wrapper maps to classes:
//! `RequestError:{json}`, `ContractNotFoundError:{json}`,
//! `AmbiguousContractError:{json}`, `OrderRejectedError:{json}`,
//! `MarketDataReroutedError:{json}`, the FIX
//! `FixOrderRejectedError:{json}`, `CancelRejectedError:{json}`,
//! `AllocationRejectedError:{json}`, `LogonError:` and `NotConnectedError:`,
//! or `TimeoutError:`, `ConnectionError:`, `InvalidArgumentError:` and
//! `IbkitError:`.
//!
//! `client.rs` binds the client API (`ibkit::Client`), `fix.rs` the FIX
//! client (`ibkit_fix::Client`), `web.rs` and the generated `web_api.rs`
//! the Web API client (`ibkit_web::Client`), and `testing.rs` the fake
//! servers of the tests; this file has the shared helpers.
//!
//! The ibkit control client is plain TypeScript (`ts/gateway.ts`, fetch
//! and WebSocket), so it also runs where the addon cannot load.

use napi::{Error, Result, Status};
use napi_derive::napi;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

// ---- errors and conversion ---------------------------------------------------

fn kind_error(kind: &str, message: impl std::fmt::Display) -> Error {
    Error::new(Status::GenericFailure, format!("{kind}:{message}"))
}

fn invalid(message: impl std::fmt::Display) -> Error {
    kind_error(ibkit::ErrorKind::InvalidArgument.name(), message)
}

fn err(e: ibkit::Error) -> Error {
    match e {
        ibkit::Error::Request(r) => kind_error(
            ibkit::ErrorKind::Request.name(),
            json!({"reqId": r.req_id, "code": r.code, "message": r.message}),
        ),
        ibkit::Error::Invalid(m) => invalid(m),
        ibkit::Error::ContractNotFound(ref contract) => kind_error(
            "ContractNotFoundError",
            json!({"contract": contract, "code": 200, "message": e.to_string()}),
        ),
        ibkit::Error::AmbiguousContract {
            ref contract,
            ref candidates,
        } => kind_error(
            "AmbiguousContractError",
            json!({"contract": contract, "candidates": candidates, "message": e.to_string()}),
        ),
        ibkit::Error::OrderRejected {
            order_id,
            code,
            ref message,
        } => kind_error(
            "OrderRejectedError",
            json!({"orderId": order_id, "code": code, "reason": message, "message": e.to_string()}),
        ),
        ibkit::Error::MarketDataRerouted {
            what,
            ref contract,
            con_id,
            ref exchange,
        } => kind_error(
            "MarketDataReroutedError",
            json!({"what": what, "contract": contract, "conId": con_id, "exchange": exchange, "message": e.to_string()}),
        ),
        other => kind_error(other.kind().name(), other),
    }
}

fn to_json<T: Serialize + ?Sized>(value: &T) -> Result<Value> {
    serde_json::to_value(value).map_err(|e| kind_error(ibkit::ErrorKind::Other.name(), e))
}

fn from_json<T: DeserializeOwned>(value: Value, what: &str) -> Result<T> {
    serde_json::from_value(value).map_err(|e| {
        invalid(format!(
            "{what} is not valid: {e}. Pass the object form of the ibkit types (camelCase fields)."
        ))
    })
}

/// The next argument of `method`, converted to `T`. A missing argument is
/// read as `null`, so optional arguments may be left out.
fn arg<T: DeserializeOwned>(
    args: &mut std::vec::IntoIter<Value>,
    index: &mut usize,
    method: &str,
) -> Result<T> {
    *index += 1;
    from_json(
        args.next().unwrap_or(Value::Null),
        &format!("Argument {index} of {method}"),
    )
}

/// Dispatch `method` to one arm; each arm names its typed arguments.
macro_rules! dispatch {
    ($method:expr, $args:expr, $what:literal, { $( $name:literal => |$($a:ident : $t:ty),*| $body:expr ),* $(,)? }) => {{
        let method: &str = &$method;
        let mut args = $args.into_iter();
        let mut index = 0usize;
        let _ = (&mut args, &mut index);
        match method {
            $( $name => {
                $( let $a: $t = $crate::arg(&mut args, &mut index, $name)?; )*
                $crate::to_json(&$body)
            } )*
            other => Err($crate::invalid(format!(concat!($what, " has no method {:?}. Use a method of the TypeScript wrapper."), other))),
        }
    }};
}

mod stream;

pub mod client;
pub mod fix;
pub mod testing;
pub mod web;
mod web_api;

/// Version of the native addon.
#[napi]
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}
