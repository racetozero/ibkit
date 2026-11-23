// The ibkit client: one connection to TWS or IB Gateway, grouped by what
// you do with it (`contracts`, `market`, `history`, `orders`, `account`,
// ...). Every request is async.
import { Account } from "./account.js"
import { ConnectionError, guard, guarded, InvalidArgumentError } from "./errors.js"
import { History, Market } from "./market.js"
import type {
  CancelOptions,
  CommissionReport,
  CompletedOrder,
  ConfigUpdate,
  ConfigUpdateResult,
  Contract,
  ContractDescription,
  ContractDetails,
  ExecutionFilter,
  ExerciseAction,
  ExerciseOptions,
  Fill,
  LogLevel,
  MarketData,
  OptionChain,
  Order,
  OrderInput,
  OrderPreview,
  OrderState,
  PriceIncrement,
  SmartComponent,
  SoftDollarTier,
  TradeStatus,
  TradeUpdate,
  TwsConfig,
  UserInfo,
  VerifyAnswer,
  VerifyChallenge,
} from "./models.js"
import type { ConnectionCore, Json, StreamCore, TradeHandleCore } from "./native.js"
import { native } from "./native.js"
import { Advisor, DisplayGroups, News, Scanner, Wsh } from "./services.js"
import { fieldsOf, toTws } from "./tws_wire.js"
import { call, fromWire, request, Subscription, toWire } from "./wire.js"

export interface ConnectOptions {
  /** Default `'127.0.0.1'`. */
  host?: string
  /** TWS 7497 (paper, the default) and 7496 (live), IB Gateway 4002
   * (paper) and 4001 (live). */
  port?: number
  /** Default 1. Each connection to one TWS needs its own; orders belong to
   * the client id that placed them, and client id 0 also sees orders placed
   * in TWS. */
  clientId?: number
  /** Seconds for the TCP connect, the handshake and the startup load
   * (default 4). */
  timeout?: number
  /** Seconds for each request (default 60); `null` waits forever. */
  requestTimeout?: number | null
  /** Do not load orders at startup (for a read-only API login). */
  readonly?: boolean
  /** The account that account requests use when they get none; default the
   * only account of the login. */
  account?: string
  /** Default `'live'`. */
  marketData?: MarketData
  /** Extra options of the API handshake, for example `'+PACEAPI'` (TWS
   * paces requests instead of refusing them over the rate limit). */
  connectOptions?: string
  /** The optional capabilities sent with the API start. */
  optionalCapabilities?: string
  /** Verify this application as a registered IB API vendor while
   * connecting: `sign` answers TWS's challenge, at once (not with a
   * Promise), and connect fails when TWS refuses the answer. With
   * `opaqueIsvKey`, the challenge has an `xyzChallenge` and the answer
   * needs an `xyzResponse`. */
  verify?: {
    apiName: string
    apiVersion: string
    opaqueIsvKey?: string
    sign: (challenge: VerifyChallenge) => VerifyAnswer
  }
}

/** Connect to TWS or IB Gateway. Close the client with `close()` or `await using`. */
export async function connect(options: ConnectOptions = {}): Promise<Client> {
  const { verify } = options
  const args = {
    host: options.host ?? "127.0.0.1",
    port: options.port ?? 7497,
    clientId: options.clientId ?? 1,
    timeout: options.timeout ?? 4,
    requestTimeout: options.requestTimeout === undefined ? 60 : options.requestTimeout,
    readonly: options.readonly ?? false,
    account: options.account ?? "",
    marketData: options.marketData ?? "live",
    connectOptions: options.connectOptions ?? "",
    optionalCapabilities: options.optionalCapabilities ?? "",
    verify: verify && {
      apiName: verify.apiName,
      apiVersion: verify.apiVersion,
      opaqueIsvKey: verify.opaqueIsvKey ?? null,
    },
  }
  const sign = verify && ((_: unknown, challenge: VerifyChallenge) => verify.sign(challenge))
  return new Client(await guarded(native.connect(args, sign)))
}

/** A connection to TWS or IB Gateway. */
export class Client implements AsyncDisposable {
  readonly contracts: Contracts
  readonly market: Market
  readonly history: History
  readonly orders: Orders
  readonly account: Account
  /** The financial advisor configuration of an advisor login. */
  readonly advisor: Advisor
  /** Market scanners: the contracts that rank highest by a scan code. */
  readonly scanner: Scanner
  /** News providers, articles, historical headlines and IB's bulletins. */
  readonly news: News
  /** Wall Street Horizon corporate events (needs a WSH subscription). */
  readonly wsh: Wsh
  /** TWS display groups: the colored groups that link TWS windows to one contract. */
  readonly displayGroups: DisplayGroups

  constructor(private readonly core: ConnectionCore) {
    this.contracts = new Contracts(core)
    this.market = new Market(core)
    this.history = new History(core)
    this.orders = new Orders(core)
    this.account = new Account(core)
    this.advisor = new Advisor(core)
    this.scanner = new Scanner(core)
    this.news = new News(core)
    this.wsh = new Wsh(core)
    this.displayGroups = new DisplayGroups(core)
  }

  get isConnected(): boolean {
    return this.core.isConnected()
  }

  /** The accounts this login can trade. */
  get accounts(): string[] {
    return this.core.accounts()
  }

  /** The API version that TWS or IB Gateway speaks. */
  get serverVersion(): number {
    return this.core.serverVersion()
  }

  /** The time of the TWS host, to the millisecond from server version 197. */
  serverTime(): Promise<Date> {
    return request(this.core, "serverTime")
  }

  /** How much TWS writes to its API log from now on. */
  setLogLevel(level: LogLevel): void {
    call(this.core, "setLogLevel", level)
  }

  /** Information about the login (server version 167 or newer). */
  userInfo(): Promise<UserInfo> {
    return request(this.core, "userInfo")
  }

  /** The TWS API settings (server version 219 or newer). */
  config(): Promise<TwsConfig> {
    return request(this.core, "config")
  }

  /** Change TWS API settings (server version 221 or newer). Read the
   * result's `errors` and `warnings`: TWS can refuse a change without an error. */
  updateConfig(update: ConfigUpdate): Promise<ConfigUpdateResult> {
    return request(this.core, "updateConfig", update)
  }

  /** Disconnect after the queued requests are sent. Open streams end and
   * pending calls fail. */
  close(): Promise<void> {
    return this.core.close()
  }

  [Symbol.asyncDispose](): Promise<void> {
    return this.close()
  }
}

/** Contract lookup and reference data. */
export class Contracts {
  constructor(private readonly core: ConnectionCore) {}

  /** The one contract that `contract` describes, with its conId and the
   * other fields IB fills in. A contract with a conId and an exchange is
   * returned as it is. Fails with `ContractNotFoundError` or
   * `AmbiguousContractError` (with the candidates). */
  resolve(contract: Partial<Contract>): Promise<Contract> {
    return request(this.core, "resolve", contract)
  }

  /** The US stock `symbol`, SMART-routed in USD. */
  stock(symbol: string): Promise<Contract> {
    return request(this.core, "stock", symbol)
  }

  /** Full details (trading hours, tick size, order types, ...) of every
   * contract that matches `contract`. */
  details(contract: Partial<Contract>): Promise<ContractDetails[]> {
    return request(this.core, "details", contract)
  }

  /** Contracts whose symbol or company name starts with `pattern`. */
  search(pattern: string): Promise<ContractDescription[]> {
    return request(this.core, "search", pattern)
  }

  /** The option chains of `underlying` (a stock, index or future), one per
   * exchange and trading class. An underlying without a conId is resolved
   * first. `exchange` is the exchange of a future's options (FOP), which TWS
   * needs for futures. */
  optionChains(
    underlying: Partial<Contract>,
    options: { exchange?: string } = {},
  ): Promise<OptionChain[]> {
    return request(this.core, "optionChains", underlying, options.exchange ?? null)
  }

  /** The price increments of market rule `ruleId` (from
   * `ContractDetails.marketRuleIds`): from each `lowEdge` price up, prices
   * move in steps of `increment`. */
  marketRule(ruleId: number): Promise<PriceIncrement[]> {
    return request(this.core, "marketRule", ruleId)
  }

  /** The exchanges that SMART routes to, for the `bboExchange` of a `Quote`. */
  smartComponents(bboExchange: string): Promise<SmartComponent[]> {
    return request(this.core, "smartComponents", bboExchange)
  }
}

const toWireOrder = (order: OrderInput): Json => toTws("Order", order, "The order")

/** A fill as `fromWire` reads it: the commission report has no execId
 * until TWS has sent it. */
function toFill(
  fill: Omit<Fill, "commissionReport"> & { commissionReport: CommissionReport },
): Fill {
  return {
    ...fill,
    commissionReport: fill.commissionReport.execId === null ? null : fill.commissionReport,
  }
}

/** Orders. */
export class Orders {
  constructor(private readonly core: ConnectionCore) {}

  /** Send a new order. The returned `Trade` follows it until it is done.
   * `order` sets any of the fields of `Order`; the others keep TWS's defaults. */
  place(contract: Partial<Contract>, order: OrderInput): Trade {
    const wire = toWireOrder(order)
    return new Trade(guard(() => this.core.place(toWire(contract), wire)))
  }

  /** The orders of this client that are not done. */
  open(): Trade[] {
    return this.core.openTrades().map((core) => new Trade(core))
  }

  /** The open orders of every client of this TWS and of TWS itself. The
   * trades of other clients are for reading: only the client that placed an
   * order can modify or cancel it. */
  async allOpen(): Promise<Trade[]> {
    return (await guarded(this.core.allOpen())).map((core) => new Trade(core))
  }

  /** Cancel every open order of every client and of TWS. */
  cancelAll(): void {
    call(this.core, "cancelAll")
  }

  /** `cancelAll` with the fields of a manual cancel (the time, the
   * operator and the manual order indicator of CME's tagging rules). */
  cancelAllWith(options: CancelOptions = {}): void {
    call(this.core, "cancelAllWith", options)
  }

  /** The order ids that TWS binds to orders from now on: orders placed in
   * TWS, and API orders that TWS gives a permId. */
  bound(): OrderBoundStream {
    return new OrderBoundStream(guard(() => this.core.orderBound()))
  }

  /** Bind orders that are placed in TWS from now on to this client, so that
   * they show in `open()` (`false` stops it). Only client id 0 can do this. */
  bindManualOrders(bind: boolean): void {
    call(this.core, "bindManualOrders", bind)
  }

  /** The orders that are done, as TWS keeps them; `apiOnly` leaves out the
   * orders placed in TWS. */
  async completed(apiOnly = false): Promise<CompletedOrder[]> {
    return request(this.core, "completed", apiOnly)
  }

  /** The executions of today (and of the last days, with `lastDays`) that
   * match `filter`, with their commission reports. */
  async executions(filter: ExecutionFilter = {}): Promise<Fill[]> {
    return (await request<Parameters<typeof toFill>[0][]>(this.core, "executions", filter)).map(
      toFill,
    )
  }

  /** Exercise `quantity` options of `contract`, or let them lapse. The
   * options name the account (default the account of the login), exercise
   * against IB's automatic exercise rules (`overrideRules`) and carry the
   * fields of a manual exercise. TWS reports the result as an order of this
   * client. */
  exercise(
    contract: Partial<Contract>,
    action: ExerciseAction,
    quantity: number,
    options: ExerciseOptions = {},
  ): void {
    call(this.core, "exercise", contract, action, quantity, options)
  }

  /** The soft dollar tiers of the account, for an order's `softDollarTier`. */
  softDollarTiers(): Promise<SoftDollarTier[]> {
    return request(this.core, "softDollarTiers")
  }

  /** The margin and commission that `order` would have, without placing it. */
  preview(contract: Partial<Contract>, order: OrderInput): Promise<OrderPreview> {
    return request(this.core, "preview", contract, toWireOrder(order))
  }
}

const DONE: ReadonlySet<string> = new Set<TradeStatus>(["filled", "cancelled", "inactive"])

/** A placed order. The getters read its current state. */
export class Trade {
  constructor(private readonly core: TradeHandleCore) {}

  get orderId(): number {
    return this.core.orderId()
  }

  get contract(): Contract {
    return fromWire(this.core.contract())
  }

  /** The order as last sent. */
  get order(): Order {
    return fromWire(this.core.order())
  }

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

  /** The OrderState of TWS's latest openOrder message: the commission and
   * margin estimates, the allocations and the reject reason; `null` until
   * TWS sends one. */
  get orderState(): OrderState | null {
    return fromWire(this.core.orderState())
  }

  /** The price of the last fill; `null` before the first fill. */
  get lastFillPrice(): number | null {
    return this.core.lastFillPrice() ?? null
  }

  /** Why TWS holds the order (for example `'locate'` for a short sale
   * that waits for shares to borrow); `null` when it does not. */
  get whyHeld(): string | null {
    return this.core.whyHeld() ?? null
  }

  /** The price cap that TWS set for a market order; `null` when there is none. */
  get marketCapPrice(): number | null {
    return this.core.marketCapPrice() ?? null
  }

  /** TWS's advanced reject JSON of the last rejection of the order; `null`
   * when there is none. */
  get advancedReject(): string | null {
    return this.core.advancedReject() ?? null
  }

  get fills(): Fill[] {
    return this.core.fills().map((fill) => toFill(fromWire(fill)))
  }

  /**
   * Wait until the order is done: `'filled'`, `'cancelled'` or `'inactive'`.
   * Fails with `OrderRejectedError` when TWS rejected it, and with the
   * signal's reason when `signal` aborts first (the order keeps working).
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
    // Done: the core gives the final status, or the rejection, at once.
    if (DONE.has(this.status)) return (await guarded(this.core.done())) as TradeStatus
    signal?.throwIfAborted()
    throw new ConnectionError(
      `The connection closed before order ${this.orderId} was done. Connect again; the order is in client.orders.open() while it works.`,
    )
  }

  /** Every status change and fill of this order since it was placed, in
   * order, then new ones as they arrive. The updates end when the order is
   * done or the connection closes. */
  updates(): AsyncGenerator<TradeUpdate, void, undefined> {
    const core = this.core
    return (async function* () {
      // Subscribed at the first read: the core replays the history, and a
      // generator that is never read holds no event queue.
      const updates = core.updates()
      try {
        for (;;) {
          const update = await guarded(updates.next())
          if (update === null) return
          yield update.type === "fill"
            ? { type: "fill", fill: toFill(fromWire(update.fill)) }
            : update
        }
      } finally {
        updates.close()
      }
    })()
  }

  /** Send the order with `changes` (any fields of `Order`) under the same
   * order id. A name that is not a field of `Order` fails, before anything
   * is sent. */
  modify(changes: Partial<OrderInput>): void {
    const unknown = Object.keys(changes).filter((key) => !fieldsOf("Order").includes(key))
    if (unknown.length > 0) {
      throw new InvalidArgumentError(
        `trade.modify got ${unknown.map((k) => JSON.stringify(k)).join(", ")}, which ${unknown.length === 1 ? "is not a field" : "are not fields"} of Order. Use the fields of Order: ${fieldsOf("Order").join(", ")}.`,
      )
    }
    const order = toTws("Order", { ...this.order, ...changes }, "The changed order")
    guard(() => this.core.modify(order))
  }

  /** Ask TWS to cancel the order. `done()` then gives `'cancelled'`, or
   * `'filled'` when the order filled first. */
  cancel(): void {
    guard(() => this.core.cancel())
  }

  /** `cancel` with the fields of a manual cancel (the time, the operator and
   * the manual order indicator of CME's tagging rules). */
  cancelWith(options: CancelOptions = {}): void {
    guard(() => this.core.cancelWith(toWire(options)))
  }
}

/** TWS binds an order to an API order id. */
export interface OrderBound {
  permId: number
  clientId: number
  orderId: number
}

/** The order bindings from `orders.bound()`, from now on. */
export class OrderBoundStream extends Subscription<OrderBound> {
  constructor(core: StreamCore) {
    super(core)
  }

  /** Stop the stream; a waiting loop ends. */
  close(): void {
    this.core.close()
  }
}
