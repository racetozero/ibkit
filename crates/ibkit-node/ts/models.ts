// Data of the client API: plain objects, `null` for a value that is absent,
// `Date` for a time and a `'YYYY-MM-DD'` string for a calendar day.
import type { Algo, AdjustableStop, OcaType } from "./fix/order.js"
import { InvalidArgumentError, guard } from "./errors.js"
import { native } from "./native.js"
import type {
  CommissionReport,
  ContractDetails,
  Contract as ContractModel,
  Execution,
  OrderCondition,
  Order as OrderModel,
} from "./tws_models.js"
import { defaultOf, fromTws, toTws } from "./tws_wire.js"

export type {
  BarStreamOptions,
  CancelOptions,
  ComboLeg,
  CommissionReport,
  ContractDescription,
  ContractDetails,
  DeltaNeutralContract,
  Dividends,
  DepthOptions,
  Efp,
  ExerciseOptions,
  Execution,
  FamilyCode,
  GenericTick,
  Halt,
  HistogramData,
  IneligibilityReason,
  NewsProvider,
  OrderAllocation,
  OrderComboLeg,
  OrderCondition,
  OrderState,
  PriceIncrement,
  Quote,
  QuoteOptions,
  RealTimeBarOptions,
  RtTrade,
  ScannerSubscription,
  SmartComponent,
  SnapshotOptions,
  SoftDollarTier,
  TagValue,
  TickOptions,
} from "./tws_models.js"

export type Side = "buy" | "sell" | "sellShort"

/** Which market data TWS sends. Delayed data needs no market data
 * subscription; frozen data is the last value from when the market closed. */
export type MarketData = "live" | "frozen" | "delayed" | "delayedFrozen"

/** Where an order is in its life. `filled`, `cancelled` and `inactive` are done. */
export type TradeStatus =
  | "pendingSubmit"
  | "preSubmitted"
  | "submitted"
  | "pendingCancel"
  | "filled"
  | "cancelled"
  | "inactive"

/** IB order type codes. Orders placed outside this API can have other codes. */
export type OrderType = "MKT" | "LMT" | "STP" | "STP LMT" | (string & {})

/** IB time-in-force codes. Orders placed outside this API can have other codes. */
export type TimeInForce = "DAY" | "GTC" | "IOC" | "GTD" | "OPG" | "FOK" | (string & {})

/** A financial instrument in IB's form. A contract from `contracts.resolve`
 * has its `conId`; the constructors below describe one for IB to resolve. */
export type Contract = ContractModel

const contract = (fields: Partial<Contract>): Contract => ({
  ...defaultOf<Contract>("Contract"),
  ...fields,
})

export const Contract = {
  stock: (symbol: string, exchange = "SMART", currency = "USD"): Contract =>
    contract({ secType: "STK", symbol, exchange, currency }),

  /** `expiry` is `YYYYMMDD` (or `YYYYMM`); `right` is `'C'` (call) or `'P'` (put). */
  option: (
    symbol: string,
    expiry: string,
    strike: number,
    right: "C" | "P",
    exchange = "SMART",
    currency = "USD",
  ): Contract =>
    contract({
      secType: "OPT",
      symbol,
      lastTradeDateOrContractMonth: expiry,
      strike,
      right,
      exchange,
      currency,
    }),

  /** `expiry` is the contract month `YYYYMM` (or a date `YYYYMMDD`). */
  future: (symbol: string, expiry: string, exchange: string, currency = "USD"): Contract =>
    contract({ secType: "FUT", symbol, lastTradeDateOrContractMonth: expiry, exchange, currency }),

  /** A currency pair such as `'EURUSD'`. */
  forex: (pair: string, exchange = "IDEALPRO"): Contract => {
    if (!/^[A-Za-z]{6}$/.test(pair)) {
      throw new InvalidArgumentError(
        `Contract.forex got the pair ${JSON.stringify(pair)}; give the two 3-letter currency codes as one string, for example 'EURUSD'.`,
      )
    }
    return contract({
      secType: "CASH",
      symbol: pair.slice(0, 3).toUpperCase(),
      currency: pair.slice(3).toUpperCase(),
      exchange,
    })
  },
}

/** An order: every field of TWS's order, with `side`, `quantity`,
 * `limitPrice` and `stopPrice` for TWS's action, totalQuantity, lmtPrice and
 * auxPrice, and `null` for IB's placeholders. Build one with the
 * constructors below and set other fields with a spread:
 * `{ ...Order.limit('buy', 100, 150), tif: 'GTC', outsideRth: true }`. */
export type Order = OrderModel

/** An order input: the fields to set; the others keep TWS's defaults. */
export type OrderInput = Partial<Order>

const order = (
  side: Side,
  quantity: number,
  orderType: string,
  limitPrice: number | null,
  stopPrice: number | null,
): Order => ({
  ...defaultOf<Order>("Order"),
  side,
  quantity,
  orderType,
  limitPrice,
  stopPrice,
})

/** Apply the IB order feature `method` of the Rust core (`ibkit_fix::IbOrder`,
 * which sets TWS's order fields) to `base`. */
const feature = (method: string, base: OrderInput, ...args: unknown[]): Order =>
  fromTws<Order>(
    "Order",
    guard(() => native.fixOrder(method, toTws("Order", base, "The order"), args)),
  )

export const Order = {
  market: (side: Side, quantity: number): Order => order(side, quantity, "MKT", null, null),
  limit: (side: Side, quantity: number, limitPrice: number): Order =>
    order(side, quantity, "LMT", limitPrice, null),
  stop: (side: Side, quantity: number, stopPrice: number): Order =>
    order(side, quantity, "STP", null, stopPrice),
  stopLimit: (side: Side, quantity: number, limitPrice: number, stopPrice: number): Order =>
    order(side, quantity, "STP LMT", limitPrice, stopPrice),

  /** `order` with an IB algo (`algoStrategy` and `algoParams`), for example
   * `Order.withAlgo(order, { type: 'adaptive', priority: 'patient' })`. */
  withAlgo: (order: OrderInput, algo: Algo): Order => feature("algo", order, algo),
  /** `order` submitted (or cancelled, with `'cancel'`) when the conditions are
   * met, also outside regular trading hours with `outsideRth`. */
  withConditions: (
    order: OrderInput,
    conditions: OrderCondition[],
    then: "submit" | "cancel" = "submit",
    outsideRth = false,
  ): Order =>
    feature(
      "conditions",
      order,
      conditions.map((c, i) => toTws("OrderCondition", c, `conditions[${i}]`)),
      then,
      outsideRth,
    ),
  /** `order` in the one-cancels-all group `group`: the group's other orders
   * are cancelled or reduced when one fills. */
  withOca: (order: OrderInput, group: string, kind: OcaType): Order =>
    feature("oca", order, group, kind),
  /** `order` with an adjustable stop: at `triggerPrice` the stop changes to
   * the adjusted order. */
  withAdjustableStop: (order: OrderInput, stop: AdjustableStop): Order =>
    feature("adjustableStop", order, stop),
}

/** Option greeks as TWS computes them; a value it did not compute is `null`. */
export interface Greeks {
  impliedVol: number | null
  delta: number | null
  gamma: number | null
  vega: number | null
  theta: number | null
  /** The option price of the model. */
  optionPrice: number | null
  underlyingPrice: number | null
  /** The present value of the dividends the underlying pays before expiry. */
  dividendsPv: number | null
}

/** Which tick-by-tick data to stream: `allLast` has every trade, also those
 * that do not count for the last price (odd lots, ...). */
export type TickKind = "last" | "allLast" | "bidAsk" | "midPoint"

/** One tick: a trade, a quote or a midpoint. */
export type Tick =
  | {
      type: "last"
      time: Date
      price: number
      size: number
      exchange: string
      specialConditions: string
      /** The price is outside the limit price band. */
      pastLimit: boolean
      /** The trade is not reported to the tape. */
      unreported: boolean
    }
  | {
      type: "bidAsk"
      time: Date
      bid: number
      ask: number
      bidSize: number
      askSize: number
      /** The bid is below the day's low. */
      bidPastLow: boolean
      /** The ask is above the day's high. */
      askPastHigh: boolean
    }
  | { type: "midPoint"; time: Date; price: number }

/** One price level of an order book. */
export interface DepthLevel {
  price: number
  size: number
  /** The market maker of a level 2 book (not SMART depth). */
  marketMaker: string | null
  /** The exchange of a SMART depth level. */
  exchange: string | null
}

/** Bids and asks, best first. */
export interface OrderBook {
  bids: DepthLevel[]
  asks: DepthLevel[]
}

/** An exchange that offers market depth. */
export interface DepthExchange {
  exchange: string
  secType: string
  listingExchange: string | null
  /** `Deep` (price levels) or `Deep2` (with market makers). */
  serviceDataType: string
  aggGroup: number | null
}

/** The options on one underlying at one exchange. */
export interface OptionChain {
  exchange: string
  underlyingConId: number
  tradingClass: string
  multiplier: number | null
  /** `'YYYY-MM-DD'`, earliest first. */
  expirations: string[]
  /** Lowest first. */
  strikes: number[]
}

// ---- history ------------------------------------------------------------------

/** How far back a request reaches from its end time, as `Period.days(5)`. */
export type Period =
  | { seconds: number }
  | { days: number }
  | { weeks: number }
  | { months: number }
  | { years: number }

export const Period = {
  seconds: (n: number): Period => ({ seconds: n }),
  days: (n: number): Period => ({ days: n }),
  weeks: (n: number): Period => ({ weeks: n }),
  months: (n: number): Period => ({ months: n }),
  years: (n: number): Period => ({ years: n }),
}

/** The length of one bar. */
export type BarSize =
  | "sec1"
  | "sec5"
  | "sec10"
  | "sec15"
  | "sec30"
  | "min1"
  | "min2"
  | "min3"
  | "min5"
  | "min10"
  | "min15"
  | "min20"
  | "min30"
  | "hour1"
  | "hour2"
  | "hour3"
  | "hour4"
  | "hour8"
  | "day"
  | "week"
  | "month"

/** Which prices bars or ticks are made of. `adjustedLast` is trades adjusted
 * for splits and dividends; `aggTrades` is aggregated trades, for crypto. */
export type WhatToShow =
  | "trades"
  | "midpoint"
  | "bid"
  | "ask"
  | "bidAsk"
  | "adjustedLast"
  | "historicalVolatility"
  | "optionImpliedVolatility"
  | "rebateRate"
  | "feeRate"
  | "yieldBid"
  | "yieldAsk"
  | "yieldBidAsk"
  | "yieldLast"
  | "aggTrades"

/** One bar. A value that TWS does not send for the data (volume of
 * midpoint bars, for example) is `null`. */
export interface Bar {
  /** The start of the bar. Daily and longer bars start at midnight UTC of
   * their trading date. */
  time: Date
  open: number
  high: number
  low: number
  close: number
  volume: number | null
  /** The volume-weighted average price. */
  wap: number | null
  /** The number of trades. */
  count: number | null
}

/** The trading sessions of a contract. */
export interface Schedule {
  /** The exchange's time zone, such as `US/Eastern`. */
  timeZone: string
  sessions: Session[]
}

export interface Session {
  /** The trading date that the session belongs to, `'YYYY-MM-DD'`. */
  date: string
  start: Date
  end: Date
}

/** An execution and its commission report, which is `null` until TWS
 * sends it (right after the execution). */
export interface Fill {
  contract: Contract
  execution: Execution
  commissionReport: CommissionReport | null
  /** The P&L the fill realized; `null` before the commission report, and
   * for a fill that opens a position. */
  realizedPnl: number | null
  /** When ibkit received the execution. */
  time: Date
}

/** A change to a trade. */
export type TradeUpdate = { type: "status"; status: TradeStatus } | { type: "fill"; fill: Fill }

/** An order that is done (filled, cancelled or inactive). */
export interface CompletedOrder {
  contract: Contract
  order: Order
  status: TradeStatus
  /** When the order was done; `null` when TWS sends no time or one in a
   * form ibkit does not know. */
  completedTime: Date | null
  /** TWS's description of the end, for example `'Filled Size: 100'`. */
  completedStatus: string
}

/** Which executions `orders.executions` returns; a field that is not set matches all. */
export interface ExecutionFilter {
  clientId?: number
  account?: string
  /** Only executions after this time. */
  since?: Date
  symbol?: string
  /** The security type as TWS writes it, for example `'STK'` or `'OPT'`. */
  secType?: string
  exchange?: string
  side?: Side
  /** Only executions of the last this many days (server version 200 or newer). */
  lastDays?: number
  /** Only executions on these days, `'YYYY-MM-DD'` (server version 200 or newer). */
  dates?: string[]
}

/** What to do with an option position; `lapse` lets it expire unexercised. */
export type ExerciseAction = "exercise" | "lapse"

/** One margin figure of an `OrderPreview`: the account value now, the change
 * that the order makes and the value after it. */
export interface MarginImpact {
  before: number | null
  change: number | null
  after: number | null
}

/** The margin and commission of an order that was not placed. */
export interface OrderPreview {
  initMargin: MarginImpact
  maintMargin: MarginImpact
  equityWithLoan: MarginImpact
  marginCurrency: string | null
  commission: number | null
  minCommission: number | null
  maxCommission: number | null
  commissionCurrency: string | null
  /** A warning TWS would show for the order, for example about its size. */
  warning: string | null
}

// ---- account ------------------------------------------------------------------

/** A tag of the account summary. `ledger` and `ledgerAll` give the cash
 * ledger (in the base currency, or in every currency) under TWS's own keys,
 * such as `CashBalance`. */
export type AccountTag =
  | "accountType"
  | "netLiquidation"
  | "totalCashValue"
  | "settledCash"
  | "accruedCash"
  | "buyingPower"
  | "equityWithLoanValue"
  | "previousDayEquityWithLoanValue"
  | "grossPositionValue"
  | "regTEquity"
  | "regTMargin"
  | "sma"
  | "initMarginReq"
  | "maintMarginReq"
  | "availableFunds"
  | "excessLiquidity"
  | "cushion"
  | "fullInitMarginReq"
  | "fullMaintMarginReq"
  | "fullAvailableFunds"
  | "fullExcessLiquidity"
  | "lookAheadNextChange"
  | "lookAheadInitMarginReq"
  | "lookAheadMaintMarginReq"
  | "lookAheadAvailableFunds"
  | "lookAheadExcessLiquidity"
  | "highestSeverity"
  | "dayTradesRemaining"
  | "dayTradesRemainingT1"
  | "dayTradesRemainingT2"
  | "dayTradesRemainingT3"
  | "dayTradesRemainingT4"
  | "leverage"
  | "ledger"
  | "ledgerAll"

/** One account value, as TWS sends it in the account summary and updates. */
export interface AccountValue {
  account: string
  /** The TWS key, such as `'NetLiquidation'` or `'CashBalance'`. */
  tag: string
  /** The value as TWS sends it (text for `AccountType`). */
  value: string
  /** `value` as a number, when it is one. */
  amount: number | null
  /** `null` for values that are not money. */
  currency: string | null
  /** The model of `account.modelValues`; `null` elsewhere. */
  modelCode: string | null
}

/** A position valued at the market. */
export interface PortfolioItem {
  account: string
  contract: Contract
  quantity: number
  marketPrice: number | null
  marketValue: number | null
  averageCost: number | null
  unrealizedPnl: number | null
  realizedPnl: number | null
}

/** The values and portfolio of one account. */
export interface AccountSnapshot {
  values: AccountValue[]
  portfolio: PortfolioItem[]
}

/** A position of an account (and model, for `account.modelPositions`). */
export interface Position {
  account: string
  modelCode: string | null
  contract: Contract
  quantity: number
  avgCost: number
}

/** Profit and loss of an account or of one position; a value TWS has not
 * computed is `null`. */
export interface Pnl {
  dailyPnl: number | null
  unrealizedPnl: number | null
  realizedPnl: number | null
  /** The position size; only for `account.positionPnl`. */
  position: number | null
  /** The market value of the position; only for `account.positionPnl`. */
  value: number | null
}

// ---- connection -----------------------------------------------------------------

/** How much TWS writes to its API log. */
export type LogLevel = "system" | "error" | "warning" | "information" | "detail"

/** The login's user information. */
export interface UserInfo {
  /** The white branding id of the login; `null` for an IB login. */
  whiteBrandingId: string | null
}

/** TWS's API vendor verification challenge. */
export interface VerifyChallenge {
  apiData: string
  /** Only in the exchange with an opaque ISV key. */
  xyzChallenge: string | null
}

/** The signed answer to a `VerifyChallenge`. */
export interface VerifyAnswer {
  apiData: string
  /** The answer to `xyzChallenge`; needed only with an opaque ISV key. */
  xyzResponse?: string | null
}

// The TWS settings that `client.config` reads and `client.updateConfig`
// changes, as IB's protobuf messages have them. A setting that TWS did not send, or that
// an update leaves as it is, is `null` (or left out of an update).

export interface TwsConfig {
  lockAndExit: LockAndExitConfig | null
  /** The confirmation messages of TWS, each with whether it shows. */
  messages: MessageConfig[]
  api: ApiConfig | null
  orders: OrdersConfig | null
}

/** Auto logoff or restart. */
export interface LockAndExitConfig {
  autoLogoffTime: string | null
  autoLogoffPeriod: string | null
  autoLogoffType: string | null
}

/** A TWS confirmation message. */
export interface MessageConfig {
  id: number | null
  title: string | null
  message: string | null
  defaultAction: string | null
  enabled: boolean | null
}

export interface ApiConfig {
  precautions: ApiPrecautions | null
  settings: ApiSettings | null
}

/** Global Configuration > API > Precautions. */
export interface ApiPrecautions {
  bypassOrderPrecautions: boolean | null
  bypassBondWarning: boolean | null
  bypassNegativeYieldConfirmation: boolean | null
  bypassCalledBondWarning: boolean | null
  bypassSameActionPairTradeWarning: boolean | null
  bypassFlaggedAccountsWarning: boolean | null
  bypassPriceBasedVolatilityWarning: boolean | null
  bypassRedirectOrderWarning: boolean | null
  bypassNoOverfillProtection: boolean | null
  bypassRouteMarketableToBbo: boolean | null
}

/** Global Configuration > API > Settings. */
export interface ApiSettings {
  readOnlyApi: boolean | null
  totalQuantityForMutualFunds: boolean | null
  downloadOpenOrdersOnConnection: boolean | null
  includeVirtualFxPositions: boolean | null
  prepareDailyPnl: boolean | null
  sendStatusUpdatesForVolatilityOrders: boolean | null
  encodeApiMessages: string | null
  socketPort: number | null
  useNegativeAutoRange: boolean | null
  createApiMessageLogFile: boolean | null
  includeMarketDataInLogFile: boolean | null
  exposeTradingScheduleToApi: boolean | null
  splitInsuredDepositFromCashBalance: boolean | null
  sendZeroPositionsForTodayOnly: boolean | null
  letApiAccountRequestsSwitchSubscription: boolean | null
  useAccountGroupsWithAllocationMethods: boolean | null
  loggingLevel: string | null
  masterClientId: number | null
  bulkDataTimeout: number | null
  componentExchSeparator: string | null
  showForexDataInTenthPips: boolean | null
  allowForexTradingInTenthPips: boolean | null
  roundAccountValuesToNearestWholeNumber: boolean | null
  sendMarketDataInLotsForUsStocks: boolean | null
  showAdvancedOrderRejectInUi: boolean | null
  rejectMessagesAboveMaxRate: boolean | null
  maintainConnectionOnIncorrectFields: boolean | null
  compatibilityModeNasdaqStocks: boolean | null
  sendInstrumentTimezone: string | null
  sendForexDataInCompatibilityMode: boolean | null
  maintainAndResubmitOrdersOnReconnect: boolean | null
  historicalDataMaxSize: number | null
  autoReportNettingEventContractTrades: boolean | null
  optionExerciseRequestType: string | null
  allowLocalhostOnly: boolean | null
  trustedIps: string[]
}

export interface OrdersConfig {
  smartRouting: SmartRoutingConfig | null
}

export interface SmartRoutingConfig {
  seekPriceImprovement: boolean | null
  preOpenReroute: boolean | null
  doNotRouteToDarkPools: boolean | null
  defaultAlgorithm: string | null
}

/** A change of the TWS settings: the settings to set (a setting left out
 * stays as it is), the warnings of an earlier attempt that you accept, and
 * whether to reset the API order id sequence. */
export interface ConfigUpdate {
  lockAndExit?: Partial<LockAndExitConfig> | null
  messages?: Partial<MessageConfig>[]
  api?: {
    precautions?: Partial<ApiPrecautions> | null
    settings?: Partial<ApiSettings> | null
  } | null
  orders?: { smartRouting?: Partial<SmartRoutingConfig> | null } | null
  acceptedWarnings?: Partial<ConfigWarning>[]
  resetApiOrderSequence?: boolean | null
}

/** A warning about a change; TWS applies the change only when the next
 * update accepts it. */
export interface ConfigWarning {
  messageId: number | null
  title: string | null
  message: string | null
}

/** TWS's answer to a `ConfigUpdate`. TWS can refuse a change without an
 * error: read `errors` and `warnings`. */
export interface ConfigUpdateResult {
  status: string | null
  message: string | null
  changedFields: string[]
  errors: string[]
  /** Accept these in a new update to apply the change. */
  warnings: ConfigWarning[]
}

// ---- services -----------------------------------------------------------------

/** Which part of the financial advisor configuration to read or replace.
 * TWS refuses `profiles` from server version 177 (it merged them into groups). */
export type AdvisorData = "groups" | "profiles" | "aliases"

/** One row of a scan result. */
export interface ScanResult {
  /** The position in the result set, from 0. */
  rank: number
  /** The contract with the market name; get the other details with `contracts.details`. */
  contractDetails: ContractDetails
  distance: string | null
  benchmark: string | null
  projection: string | null
  /** The legs of a combo, as TWS describes them. */
  legs: string | null
}

/** The body of a news article: text or HTML, or a binary document (usually a
 * PDF) in base64. */
export type NewsArticle = { type: "text"; text: string } | { type: "binary"; base64: string }

/** One historical news headline. */
export interface NewsHeadline {
  time: Date
  provider: string
  /** Read the article with `news.article` and this id. */
  articleId: string
  headline: string
  /** More data about the article that a live headline can carry, as TWS
   * sends it; `null` for historical headlines. */
  extraData: string | null
}

/** The kind of an IB news bulletin. */
export type BulletinKind = "regular" | "exchangeUnavailable" | "exchangeAvailable"

/** One IB news bulletin. */
export interface Bulletin {
  id: number
  kind: BulletinKind
  message: string
  /** The exchange the bulletin is about. */
  exchange: string
}

/** Which events `wsh.events` returns: those of one contract, or those that a
 * WSH filter (see `wsh.meta`) selects, such as `{ watchlist: ['8314'] }`. */
export type WshEvents = { type: "contract"; conId: number } | { type: "filter"; json: unknown }

/** A request for Wall Street Horizon events; build it with
 * `WshFilter.contract(conId)` or `WshFilter.filter(json)` and set the other
 * fields. */
export interface WshFilter {
  events: WshEvents
  /** Add the events of the contracts on the TWS watchlists. */
  fillWatchlist?: boolean
  /** Add the events of the contracts in the portfolio. */
  fillPortfolio?: boolean
  /** Add the events of the competitors of the contracts. */
  fillCompetitors?: boolean
  /** The first day of events, `'YYYY-MM-DD'`. */
  start?: string | null
  /** The last day of events, `'YYYY-MM-DD'`. */
  end?: string | null
  /** The maximum number of events. */
  limit?: number | null
}

export const WshFilter = {
  contract: (conId: number, fields: Omit<WshFilter, "events"> = {}): WshFilter => ({
    ...fields,
    events: { type: "contract", conId },
  }),
  filter: (json: unknown, fields: Omit<WshFilter, "events"> = {}): WshFilter => ({
    ...fields,
    events: { type: "filter", json },
  }),
}

/** The contract of a TWS display group: none, one contract at an exchange,
 * or a combo (TWS does not say which). */
export type DisplayGroupContract =
  | { type: "empty" }
  | { type: "contract"; conId: number; exchange: string }
  | { type: "combo" }
