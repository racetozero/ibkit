// Error classes. The native addon prefixes each message with its kind.
import type { Json } from "./native.js"
import type { Contract } from "./tws_models.js"
import { fromTws } from "./tws_wire.js"

/** Base class of every ibkit error. */
export class IbkitError extends Error {
  override name = "IbkitError"
}

/** IB answered a request with an error message. */
export class RequestError extends IbkitError {
  override name = "RequestError"
  constructor(
    readonly reqId: number,
    readonly code: number,
    message: string,
  ) {
    super(`API error ${code} for request ${reqId}: ${message}`)
  }
}

/** IB has no contract that matches the description. */
export class ContractNotFoundError extends IbkitError {
  override name = "ContractNotFoundError"
  constructor(
    /** The contract as given, for example `STK XYZ SMART USD`. */
    readonly contract: string,
    /** TWS's error code, 200. */
    readonly code: number,
    message: string,
  ) {
    super(message)
  }
}

/** Several contracts match the description; `candidates` holds them. */
export class AmbiguousContractError extends IbkitError {
  override name = "AmbiguousContractError"
  constructor(
    readonly contract: string,
    readonly candidates: Contract[],
    message: string,
  ) {
    super(message)
  }
}

/** IB rejected an order with error `code`; `reason` is IB's text.
 * `TwsOrderRejectedError` (TWS API, with `orderId`) and
 * `FixOrderRejectedError` (FIX, with `clOrdId`) derive from it. */
export class OrderRejectedError extends IbkitError {
  override name = "OrderRejectedError"
  constructor(
    readonly code: number,
    readonly reason: string,
    message: string,
  ) {
    super(message)
  }
}

/** TWS rejected the order `orderId`. */
export class TwsOrderRejectedError extends OrderRejectedError {
  override name = "TwsOrderRejectedError"
  constructor(
    readonly orderId: number,
    code: number,
    reason: string,
    message: string,
  ) {
    super(code, reason, message)
  }
}

/** TWS has no `what` (`'market data'` or `'market depth'`) for `contract`
 * (a stock or forex CFD, as ibkit describes it) and points to the
 * underlying: request the data of `conId` at `exchange` instead. */
export class MarketDataReroutedError extends IbkitError {
  override name = "MarketDataReroutedError"
  constructor(
    readonly what: string,
    readonly contract: string,
    readonly conId: number,
    readonly exchange: string,
    message: string,
  ) {
    super(message)
  }
}

/** The connection is closed or could not be opened. */
export class ConnectionError extends IbkitError {
  override name = "ConnectionError"
}

/** IB refused the FIX logon. */
export class LogonError extends ConnectionError {
  override name = "LogonError"
}

/** The FIX session is not logged on now (it reconnects). */
export class NotConnectedError extends ConnectionError {
  override name = "NotConnectedError"
}

/** IB rejected the FIX order `clOrdId` (39=8); `code` is OrdRejReason
 * (103) and `reason` IB's text (58). `@ibkit/node/fix` exports it as
 * `OrderRejectedError`. */
export class FixOrderRejectedError extends OrderRejectedError {
  override name = "FixOrderRejectedError"
  constructor(
    readonly clOrdId: string,
    code: number,
    reason: string,
    message: string,
  ) {
    super(code, reason, message)
  }
}

/** IB refused to modify or cancel a FIX order (35=9); `code` is
 * CxlRejReason (102): 0 too late, 1 unknown order, 2 broker option, 3
 * already pending. The order works on unchanged. */
export class CancelRejectedError extends IbkitError {
  override name = "CancelRejectedError"
  constructor(
    readonly clOrdId: string,
    /** `'modify'` or `'cancel'`. */
    readonly request: string,
    readonly code: number,
    readonly reason: string,
    message: string,
  ) {
    super(message)
  }
}

/** IB rejected a FIX allocation (87=1); `code` is AllocRejCode (88). */
export class AllocationRejectedError extends IbkitError {
  override name = "AllocationRejectedError"
  constructor(
    readonly allocId: string,
    readonly code: number,
    readonly reason: string,
    message: string,
  ) {
    super(message)
  }
}

/** A Web API request got an HTTP error status; `body` is IBKR's answer. */
export class HttpStatusError extends IbkitError {
  override name = "HttpStatusError"
  constructor(
    readonly method: string,
    readonly url: string,
    readonly status: number,
    readonly body: string,
    message: string,
  ) {
    super(message)
  }
}

/** A Web API answer does not have the form of its type (`typeName`); the
 * raw JSON is in `body`, and `client.request` returns it as it is. */
export class DecodeError extends IbkitError {
  override name = "DecodeError"
  constructor(
    readonly method: string,
    readonly url: string,
    readonly typeName: string,
    readonly body: string,
    message: string,
  ) {
    super(message)
  }
}

/** OAuth signing or key handling of the Web API failed. */
export class OAuthError extends IbkitError {
  override name = "OAuthError"
}

/** IBKR did not accept a Web API order; `reason` is IBKR's text. */
export class WebOrderRejectedError extends IbkitError {
  override name = "WebOrderRejectedError"
  constructor(
    readonly reason: string,
    message: string,
  ) {
    super(message)
  }
}

/** A request did not finish in time. */
export class TimeoutError extends IbkitError {
  override name = "TimeoutError"
}

/** An argument has the wrong form or value. */
export class InvalidArgumentError extends IbkitError {
  override name = "InvalidArgumentError"
}

/** Convert an error thrown by the native addon to its class. */
export function convert(error: unknown): unknown {
  if (!(error instanceof Error)) return error
  const colon = error.message.indexOf(":")
  const kind = error.message.slice(0, colon)
  const text = error.message.slice(colon + 1)
  switch (kind) {
    case "RequestError": {
      const r = JSON.parse(text) as { reqId: number; code: number; message: string }
      return new RequestError(r.reqId, r.code, r.message)
    }
    case "ContractNotFoundError": {
      const e = JSON.parse(text) as { contract: string; code: number; message: string }
      return new ContractNotFoundError(e.contract, e.code, e.message)
    }
    case "AmbiguousContractError": {
      const e = JSON.parse(text) as { contract: string; candidates: Contract[]; message: string }
      const candidates = e.candidates.map((c) =>
        fromTws<Contract>("Contract", c as unknown as Json),
      )
      return new AmbiguousContractError(e.contract, candidates, e.message)
    }
    case "OrderRejectedError": {
      const e = JSON.parse(text) as {
        orderId: number
        code: number
        reason: string
        message: string
      }
      return new TwsOrderRejectedError(e.orderId, e.code, e.reason, e.message)
    }
    case "MarketDataReroutedError": {
      const e = JSON.parse(text)
      return new MarketDataReroutedError(e.what, e.contract, e.conId, e.exchange, e.message)
    }
    case "FixOrderRejectedError": {
      const e = JSON.parse(text) as {
        clOrdId: string
        code: number
        reason: string
        message: string
      }
      return new FixOrderRejectedError(e.clOrdId, e.code, e.reason, e.message)
    }
    case "CancelRejectedError": {
      const e = JSON.parse(text) as {
        clOrdId: string
        request: string
        code: number
        reason: string
        message: string
      }
      return new CancelRejectedError(e.clOrdId, e.request, e.code, e.reason, e.message)
    }
    case "AllocationRejectedError": {
      const e = JSON.parse(text) as {
        allocId: string
        code: number
        reason: string
        message: string
      }
      return new AllocationRejectedError(e.allocId, e.code, e.reason, e.message)
    }
    case "HttpStatusError": {
      const e = JSON.parse(text) as {
        method: string
        url: string
        status: number
        body: string
        message: string
      }
      return new HttpStatusError(e.method, e.url, e.status, e.body, e.message)
    }
    case "DecodeError": {
      const e = JSON.parse(text) as {
        method: string
        url: string
        typeName: string
        body: string
        message: string
      }
      return new DecodeError(e.method, e.url, e.typeName, e.body, e.message)
    }
    case "WebOrderRejectedError": {
      const e = JSON.parse(text) as { reason: string; message: string }
      return new WebOrderRejectedError(e.reason, e.message)
    }
    case "OAuthError":
      return new OAuthError(text)
    case "ConnectionError":
      return new ConnectionError(text)
    case "LogonError":
      return new LogonError(text)
    case "NotConnectedError":
      return new NotConnectedError(text)
    case "TimeoutError":
      return new TimeoutError(text)
    case "InvalidArgumentError":
      return new InvalidArgumentError(text)
    case "IbkitError":
      return new IbkitError(text)
    default:
      return error
  }
}

/** Run `f` and convert a native error. */
export function guard<T>(f: () => T): T {
  try {
    return f()
  } catch (error) {
    throw convert(error)
  }
}

/** Await `p` and convert a native error. */
export async function guarded<T>(p: Promise<T>): Promise<T> {
  try {
    return await p
  } catch (error) {
    throw convert(error)
  }
}
