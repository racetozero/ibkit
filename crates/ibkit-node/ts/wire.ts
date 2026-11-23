// The one place where values cross to and from the native addon. The addon
// speaks the Rust types' camelCase serde form. A field crosses under its
// camelCase Rust name, except the ones below that serde gives IB's name; a
// time crosses as an RFC 3339 string (or, for `Quote.time` and `Fill.time`,
// as seconds since the epoch) and becomes a `Date`, and a `Date` input
// crosses as RFC 3339.
import { guard, guarded } from "./errors.js"
import type { ConnectionCore, Json, StreamCore } from "./native.js"
import { fromTws, wireTypeOf } from "./tws_wire.js"

const TIME = /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(\.\d+)?(Z|[+-]\d{2}:\d{2})$/

/** The serde name of a field by its camelCase Rust name, where they differ. */
const SERDE = new Map<string, string>(
  Object.entries({
    accountId: "accountID", // FamilyCode
    familyCode: "familyCodeStr", // FamilyCode
    bypassRouteMarketableToBbo: "bypassRouteMarketableToBBO", // ApiPrecautions
    prepareDailyPnl: "prepareDailyPnL", // ApiSettings
    showForexDataInTenthPips: "showForexDataIn1_10Pips", // ApiSettings
    allowForexTradingInTenthPips: "allowForexTradingIn1_10Pips", // ApiSettings
    trustedIps: "trustedIPs", // ApiSettings
    resetApiOrderSequence: "resetAPIOrderSequence", // ConfigUpdate
  }),
)
const RUST = new Map<string, string>([
  ...[...SERDE].map(([rust, serde]): [string, string] => [serde, rust]),
  // SoftDollarTier; only read, as `value` is the field of other inputs.
  ["val", "value"],
])

/** A wire value with Rust field names, its times as `Date`s and the TWS
 * wire types in it as their models (see tws_wire.ts). */
export function fromWire(value: Json, key = ""): Json {
  if (typeof value === "string") return TIME.test(value) ? new Date(value) : value
  if (typeof value === "number") return key === "time" ? new Date(value * 1000) : value
  if (Array.isArray(value)) return value.map((item) => fromWire(item))
  if (value !== null && typeof value === "object") {
    const type = wireTypeOf(value)
    if (type !== undefined) return fromTws(type, value)
    return Object.fromEntries(
      Object.entries(value).map(([k, v]) => [RUST.get(k) ?? k, fromWire(v, k)]),
    )
  }
  return value
}

/** An input as the addon reads it: serde field names, `Date`s as RFC 3339,
 * the `toJSON()` form of an object that has one, and without the fields
 * that are `undefined` or `null` (the Rust side fills their defaults: for
 * the TWS wire types, IB's placeholders that a `null` stands for). */
export function toWire(value: unknown): Json {
  if (value instanceof Date) return value.toISOString()
  // A class with a wire form of its own (the FIX `Order`).
  if (
    value !== null &&
    typeof value === "object" &&
    "toJSON" in value &&
    typeof value.toJSON === "function"
  ) {
    return toWire(value.toJSON())
  }
  if (Array.isArray(value)) return value.map(toWire)
  if (value !== null && typeof value === "object") {
    return Object.fromEntries(
      Object.entries(value)
        .filter(([, v]) => v !== undefined && v !== null)
        .map(([k, v]) => [SERDE.get(k) ?? k, toWire(v)]),
    )
  }
  return value
}

/**
 * The items of a native stream. Iterate with `for await`; leaving the loop,
 * `close()` or disposing ends the subscription. A TWS refusal or a
 * disconnect ends the loop with an error.
 */
export abstract class Subscription<T> implements AsyncIterable<T>, Disposable, AsyncDisposable {
  constructor(
    protected readonly core: StreamCore,
    private readonly read: (item: Json) => T = fromWire,
  ) {}

  async *[Symbol.asyncIterator](): AsyncGenerator<T, void, undefined> {
    try {
      for (;;) {
        const item = await guarded(this.core.next())
        if (item === null) return
        yield this.read(item)
      }
    } finally {
      this.close()
    }
  }

  /** Cancel the subscription; a waiting loop ends. */
  abstract close(): void

  [Symbol.dispose](): void {
    this.close()
  }

  async [Symbol.asyncDispose](): Promise<void> {
    this.close()
  }
}

/** Send the request `method` of the client and read its answer. */
export async function request<T>(
  core: ConnectionCore,
  method: string,
  ...args: unknown[]
): Promise<T> {
  return fromWire(await guarded(core.request(method, args.map(toWire))))
}

/** Run the immediate request `method` of the client. */
export function call(core: ConnectionCore, method: string, ...args: unknown[]): void {
  guard(() => core.call(method, args.map(toWire)))
}
