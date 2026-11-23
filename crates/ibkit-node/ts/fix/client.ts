// The FIX client: one logged-on FIX session with IB, in the shape of the TWS
// API's client. Its orders are `Trade`s whose state comes from IB's
// ExecutionReports.
import { guard, guarded } from "../errors.js"
import type { FixClientCore, FixTradeCore, StreamCore } from "../native.js"
import { native } from "../native.js"
import { Subscription, fromWire, toWire } from "../wire.js"
import type {
  Allocation,
  AllocationAck,
  Bulletin,
  Contract,
  ExecutionReport,
  Fill,
  Message,
  TradeStatus,
  TradeUpdate,
  WhatIf,
} from "./models.js"
import { type Extras, type Leg, Order } from "./order.js"

export interface ConnectOptions {
  /** Default `'127.0.0.1'`. */
  host?: string
  /** The port of IB's FIX gateway, or of your stunnel or VPN end point. */
  port: number
  /** SenderCompID (49): your IB user name, unless IB agreed another value. */
  senderCompId: string
  /** TargetCompID (56), default `'IB'`. */
  targetCompId?: string
  /** SenderSubID (50). */
  senderSubId?: string
  /** TargetSubID (57). */
  targetSubId?: string
  /** OnBehalfOfCompID (115) and OnBehalfOfSubID (116) on every message, for
   * a service bureau that sends for its clients. */
  onBehalfOf?: { compId: string; subId?: string }
  /** The IB account (1) for orders, cancels and status requests that set
   * none. IB rejects orders without one. */
  account: string
  /** Connect over TLS: `caFile` is a PEM file with the CA or server
   * certificate, and `serverName` (default `host`) must be in the
   * certificate that IB (or your stunnel) presents. */
  tls?: { caFile: string; serverName?: string }
  /** Keep sequence numbers and sent messages in this file (and
   * `<file>.msgs`), so a restarted process continues the session and can
   * resend what IB missed. Without it they live in memory. */
  store?: string
  /** HeartBtInt (108) in seconds, default 30; IB may answer with another. */
  heartbeat?: number
  /** Log on with ResetSeqNumFlag (141=Y): both sequences start at 1. */
  resetOnLogon?: boolean
  /** Send FIXCOMP (zlib) blocks; IB enables compression per session. */
  compression?: boolean
  /** Seconds for the connection and the logon (default 10). */
  timeout?: number
  /** Seconds for each request (default 60); `null` waits forever. */
  requestTimeout?: number | null
  /** Seconds that IB's SendingTime (52) may differ from the local clock
   * (default 120); a message outside it ends the session. `null` does not
   * check. */
  maxLatency?: number | null
  /** More tags on the Logon (35=A) as `[tag, value]` pairs, for example
   * IB's 553 (Username) and 554 (Password) when IB asks for them. */
  logonFields?: [number, string | number][]
  /** When the session drops, log on again after this many seconds (and
   * again, until it works or the client closes). Trades keep their state,
   * and the resend of what was missed updates them. */
  reconnect?: number | null
  /** SenderLocationID (142) for orders that set none; IB requires it on
   * futures (for example `'US,NY'`). */
  senderLocationId?: string
}

/** Log on to IB's FIX gateway. Close the client with `close()` or `await using`. */
export async function connect(options: ConnectOptions): Promise<Client> {
  const args = {
    host: options.host ?? "127.0.0.1",
    port: options.port,
    senderCompId: options.senderCompId,
    targetCompId: options.targetCompId ?? "IB",
    senderSubId: options.senderSubId ?? null,
    targetSubId: options.targetSubId ?? null,
    onBehalfOf: options.onBehalfOf ?? null,
    account: options.account,
    tls: options.tls ?? null,
    store: options.store ?? null,
    heartbeat: options.heartbeat ?? 30,
    resetOnLogon: options.resetOnLogon ?? false,
    compression: options.compression ?? false,
    timeout: options.timeout ?? 10,
    requestTimeout: options.requestTimeout === undefined ? 60 : options.requestTimeout,
    reconnect: options.reconnect ?? null,
    senderLocationId: options.senderLocationId ?? null,
    maxLatency: options.maxLatency === undefined ? 120 : options.maxLatency,
    logonFields: (options.logonFields ?? []).map(([tag, value]) => [tag, String(value)]),
  }
  return new Client(await guarded(native.fixConnect(args)))
}

/** A logged-on FIX session with IB. */
export class Client implements Disposable, AsyncDisposable {
  readonly orders: Orders
  /** Post-trade allocations. */
  readonly allocations: Allocations

  constructor(private readonly core: FixClientCore) {
    this.orders = new Orders(core)
    this.allocations = new Allocations(core)
  }

  /** The IB account that orders, cancels and status requests go to (tag 1)
   * when the order sets none. */
  get account(): string {
    return this.core.account()
  }

  /** True while the session is logged on. */
  get isConnected(): boolean {
    return this.core.isConnected()
  }

  /** IB's bulletins (35=B) from now on, when the session is set up for them. */
  bulletins(): Feed<Bulletin> {
    return new Feed(this.core.feed("bulletins"))
  }

  /** Every ExecutionReport from now on: of this client's orders, of orders
   * placed in TWS or by an earlier process, liquidations, and the reports of
   * a drop-copy session. */
  reports(): Feed<ExecutionReport> {
    return new Feed(this.core.feed("reports"))
  }

  /** Every application message IB sends, from now on. */
  messages(): Feed<Message> {
    return new Feed(this.core.feed("messages"))
  }

  /** Send any application message; the session adds the header. Use it for
   * what this API does not cover; IB rejects message types other than D, F,
   * G, H, J, AB and AC. */
  send(message: Message): void {
    guard(() =>
      this.core.send(
        message.msgType,
        message.fields.map(([tag, value]) => [tag, String(value)]),
      ),
    )
  }

  /** Log out. Open feeds end and waiting calls fail. */
  close(): void {
    this.core.close()
  }

  [Symbol.dispose](): void {
    this.close()
  }

  async [Symbol.asyncDispose](): Promise<void> {
    this.close()
  }
}

/** What IB sends on the session, from now on. A reader that falls far
 * behind skips the oldest items. It ends when the session closes. */
export class Feed<T> extends Subscription<T> {
  constructor(core: StreamCore) {
    super(core, (item) => item)
  }

  /** Stop reading; a waiting loop ends. */
  close(): void {
    this.core.close()
  }
}

/** Orders. */
export class Orders {
  constructor(private readonly core: FixClientCore) {}

  /** Send a new order (35=D). The returned `Trade` follows it until it is
   * done. The order's account defaults to the client's account. */
  place(contract: Partial<Contract>, order: Order): Trade {
    return new Trade(guard(() => this.core.place(toWire(contract), toWire(order))))
  }

  /** `place` with the IB tags that have no `Order` field. */
  placeWith(contract: Partial<Contract>, order: Order, extras: Extras): Trade {
    return new Trade(guard(() => this.core.place(toWire(contract), toWire(order), toWire(extras))))
  }

  /** Send a combo order (35=AB): `contract` is the combo (symbol, exchange,
   * currency), each leg has its own side. IB reads the price as a debit
   * (positive) or credit (negative) and recommends a BUY with the sides on
   * the legs. */
  placeCombo(contract: Partial<Contract>, legs: Leg[], order: Order, extras: Extras = {}): Trade {
    return new Trade(
      guard(() =>
        this.core.placeCombo(toWire(contract), toWire(legs), toWire(order), toWire(extras)),
      ),
    )
  }

  /** Exercise or lapse an option position (35=D with 6809 and 8012). IB
   * enables this per session and specifies the side, order type and price
   * that `order` carries; IB takes only irrevocable lapses. */
  exercise(
    contract: Partial<Contract>,
    order: Order,
    kind: "exercise" | "lapse",
    revocable = false,
  ): Trade {
    return new Trade(
      guard(() => this.core.exercise(toWire(contract), toWire(order), kind, revocable)),
    )
  }

  /** The margin and commission effect of `order` without placing it
   * (what-if, 6091=1). Fails with `OrderRejectedError` when IB rejects the preview. */
  preview(contract: Partial<Contract>, order: Order): Promise<WhatIf> {
    return guarded(this.core.preview(toWire(contract), toWire(order)))
  }

  /** Every open order of the account (35=H with ClOrdID `*`), also those
   * placed in TWS or by an earlier process; each follows its order from now on. */
  async status(): Promise<Trade[]> {
    return (await guarded(this.core.status())).map((core) => new Trade(core))
  }

  /** The orders of this client that are not done, without asking IB. */
  open(): Trade[] {
    return this.core.open().map((core) => new Trade(core))
  }
}

const DONE: ReadonlySet<string> = new Set<TradeStatus>(["filled", "cancelled", "inactive"])

/** A placed FIX order. The getters read its current state. */
export class Trade {
  constructor(private readonly core: FixTradeCore) {}

  /** The ClOrdID that IB last accepted for this order. */
  get clOrdId(): string {
    return this.core.clOrdId()
  }

  /** Every ClOrdID of the order, first to last: the order, then each modify
   * and cancel request. */
  get clOrdIds(): string[] {
    return this.core.clOrdIds()
  }

  /** IB's OrderID (37); empty until IB acknowledges the order. */
  get orderId(): string {
    return this.core.orderId()
  }

  get contract(): Contract {
    return fromWire(this.core.contract())
  }

  /** The order as IB last accepted it. */
  get order(): Order {
    return new Order(this.core.order())
  }

  /** From OrdStatus (39) of IB's last report. */
  get status(): TradeStatus {
    return this.core.status() as TradeStatus
  }

  get filled(): number {
    return this.core.filled()
  }

  get remaining(): number {
    return this.core.remaining()
  }

  /** The average price of the fills so far; `null` before the first fill. */
  get avgFillPrice(): number | null {
    return this.core.avgFillPrice() ?? null
  }

  get fills(): Fill[] {
    return fromWire(this.core.fills()) as Fill[]
  }

  /** Every ExecutionReport of this order, first to last. */
  get reports(): ExecutionReport[] {
    return this.core.reports()
  }

  /**
   * Wait until the order is done: `'filled'`, `'cancelled'` or `'inactive'`.
   * Fails with `OrderRejectedError` when IB rejected it, with
   * `ConnectionError` when the session ended first, and with the signal's
   * reason when `signal` aborts first (the order keeps working).
   */
  async done(options: { signal?: AbortSignal } = {}): Promise<TradeStatus> {
    const { signal } = options
    signal?.throwIfAborted()
    const updates = this.core.updates()
    const abort = () => updates.close()
    signal?.addEventListener("abort", abort)
    try {
      while (!DONE.has(this.status) && (await guarded(updates.next())) !== null) {}
    } finally {
      signal?.removeEventListener("abort", abort)
      updates.close()
    }
    if (!DONE.has(this.status)) signal?.throwIfAborted()
    // Done or the session ended: the core gives the outcome at once.
    return (await guarded(this.core.done())) as TradeStatus
  }

  /** Every status change and fill of this order since it was placed, in
   * order, then new ones as they arrive. The updates end when the order is
   * done or the session closes. */
  updates(): AsyncGenerator<TradeUpdate, void, undefined> {
    const core = this.core
    return (async function* () {
      const updates = core.updates()
      try {
        for (;;) {
          const update = await guarded(updates.next())
          if (update === null) return
          yield fromWire(update) as TradeUpdate
        }
      } finally {
        updates.close()
      }
    })()
  }

  /** Send `changes` over the current order as its new version (35=G, or
   * 35=AC for a combo) with a new ClOrdID, and wait for IB's answer. IB
   * changes quantity, prices, DAY/GTC, expiry, order reference and
   * adjustable stops; combos only quantity and price. Fails with
   * `CancelRejectedError` when IB refuses; the order then works on unchanged. */
  modify(changes: Partial<Order>): Promise<void> {
    const order = new Order({ ...this.order, ...changes })
    return guarded(this.core.modify(toWire(order)))
  }

  /** Pause the order (a modify with 6521=1); `resume()` starts it again. */
  pause(): Promise<void> {
    return guarded(this.core.pause())
  }

  resume(): Promise<void> {
    return guarded(this.core.resume())
  }

  /** Ask IB to cancel the order (35=F) and wait until it is cancelled.
   * Fails with `CancelRejectedError` when IB refuses, for example when the
   * order filled first. */
  cancel(): Promise<void> {
    return guarded(this.core.cancel())
  }

  /** Ask IB for the status of this order (35=H) and wait for the answer. */
  async refresh(): Promise<TradeStatus> {
    return (await guarded(this.core.refresh())) as TradeStatus
  }
}

/** Post-trade allocations (35=J). IB acks each one at once, usually as
 * `received`, and accepts or rejects it after the allocation deadline, on
 * `acks()`. */
export class Allocations {
  constructor(private readonly core: FixClientCore) {}

  /** Send a new allocation and wait for IB's first ack. Fails with
   * `AllocationRejectedError` when IB rejects it at once. */
  send(allocation: Allocation): Promise<AllocationAck> {
    return guarded(this.core.allocate("send", null, toWire(allocation)))
  }

  /** Replace the allocation `allocId` (before the deadline). */
  replace(allocId: string, allocation: Allocation): Promise<AllocationAck> {
    return guarded(this.core.allocate("replace", allocId, toWire(allocation)))
  }

  /** Cancel the allocation `allocId` (before the deadline). */
  cancel(allocId: string, allocation: Allocation): Promise<AllocationAck> {
    return guarded(this.core.allocate("cancel", allocId, toWire(allocation)))
  }

  /** Every AllocationAck (35=P) from now on, also the accept or reject that
   * IB sends after the deadline. */
  acks(): Feed<AllocationAck> {
    return new Feed(this.core.feed("acks"))
  }
}
