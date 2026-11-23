// IB's FIX order types and features on the TWS wire `Order`, and the IB
// tags that have no `Order` field (`Extras`). The Rust side lowers each
// constructor and builder method into `Order` fields, so the order to tag
// mapping lives in one place (`ibkit_fix::IbOrder`).
//
// The unions below separate their object members with commas:
// scripts/check_api_map.py reads a union's variants up to its first semicolon,
// and `// prettier-ignore` keeps the formatter from changing them.
import { guard } from "../errors.js"
import { type Json, native } from "../native.js"
import type { Contract } from "../tws_models.js"
import type { Order as WireOrder } from "../types.js"
import { DEFAULTS } from "../types.js"
import { fromTws, toTws } from "../tws_wire.js"
import { toWire } from "../wire.js"

/** Buy or sell. A short sale is a sell marked with `order.shortSale(...)`. */
export type Side = "buy" | "sell"

/** A trailing amount: an absolute price offset or a percentage. */
export type Trail = { amount: number } | { percent: number }

/** Peg-to-best options; a field that is not set keeps IB's default. */
export interface PegBest {
  /** Smallest size of the better orders to compete with (8411, IB default 100). */
  minCompeteSize?: number
  /** How far the price may move to compete (8412): a price offset, or
   * `'upToMid'` to compete up to the midpoint. */
  competeAgainstBestOffset?: number | "upToMid"
  /** Offsets from the midpoint at even and odd ticks (8403, 8404). */
  evenMidOffset?: number
  oddMidOffset?: number
}

/** An option order pegged to the stock price by a delta (BOX only). */
export interface PegToStock {
  /** The first limit price (99). */
  startingPrice: number
  /** The stock price the midpoint is compared with (6151). */
  referencePrice: number
  /** Percent, -100 to 100 (6154). */
  delta: number
  /** The order is cancelled when the stock leaves this range (6152, 6153). */
  range?: [lower: number, upper: number]
}

/** A pegged-to-benchmark order. */
export interface PegToBenchmark {
  startingPrice: number
  /** Price of the reference contract (6580). */
  referencePrice: number
  range?: [lower: number, upper: number]
  /** The peg moves `amount` per `perReferenceChange` of the reference
   * (6938, 6939); `decrease` moves it the other way. */
  change?: { amount: number; perReferenceChange: number; decrease?: boolean }
}

/** A server-managed volatility order (9816 and the fields after it). */
export interface Volatility {
  /** Implied volatility in percent (9816). */
  percent: number
  /** VolatType (6280). */
  period: "daily" | "annual"
  /** Update the limit price as the volatility calculation changes (6275=2). */
  continuousUpdate?: boolean
  /** UnderlyingRefPrice (6279). */
  reference: "midpoint" | "bidOrAsk"
  /** The hedge order IB sends when the option fills (6290); default `'none'`. */
  hedge?: "none" | "market" | "limit" | "relative"
  /** The order is cancelled when the underlying leaves this range (6152, 6153). */
  underlyingRange?: [lower: number, upper: number]
}

/** Start and end of an algo (8708, 8702), as TWS times (`yyyymmdd-hh:mm:ss`
 * UTC or `hh:mm:ss US/Eastern`), and whether it may run past the end (8700). */
export interface AlgoWindow {
  start?: string
  end?: string
  allowPastEnd?: boolean
}

/** RiskAversion (8707). */
export type RiskAversion = "aggressive" | "passive" | "neutral" | "getDone"

/** An IB algo (18=e, 847=strategy). IB runs algos in regular trading hours
 * only; percentages are fractions (0.1 is 10 %). */
// prettier-ignore
export type Algo =
  | { type: 'vwap', maxPctVol?: number, window?: AlgoWindow, noTakeLiq?: boolean, /** EU exchanges only (8720). */ optOutClosingAuction?: boolean }
  | { type: 'pctVol', pctVol: number, window?: AlgoWindow, noTakeLiq?: boolean, /** Futures only (8762). */ includeBlockTrades?: boolean }
  | { type: 'arrivalPx', maxPctVol: number, riskAversion: RiskAversion, window?: AlgoWindow, forceCompletion?: boolean }
  | { type: 'twap', window?: AlgoWindow }
  | { type: 'darkIce', displaySize: number, window?: AlgoWindow }
  | { type: 'accumulateDistribute', componentSize: number, /** Seconds (8713). */ timeBetweenOrders?: number, randomizeTime?: boolean, randomizeSize?: boolean, catchUp?: boolean, waitForFill?: boolean, window?: AlgoWindow }
  | { type: 'adaptive', priority: 'urgent' | 'normal' | 'patient' }
  | { type: 'closePx', maxPctVol: number, riskAversion: RiskAversion, start?: string, forceCompletion?: boolean }
  | { type: 'minImpact', maxPctVol: number }
  | { type: 'balanceImpactRisk', maxPctVol: number, riskAversion: RiskAversion, forceCompletion?: boolean }

/** OCAHandlingMethod (6209) of an OCA group. */
export type OcaType = "cancelWithBlock" | "reduceWithBlock" | "reduceNonBlock"

/** An adjustable stop (6257 to 6269): when the price reaches `trigger`, the
 * stop order becomes `adjusted`. */
export interface AdjustableStop {
  trigger: number
  // prettier-ignore
  adjusted:
    | { type: 'stop', stop: number }
    | { type: 'stopLimit', stop: number, limit: number }
    | { type: 'trail', stop: number, trail: Trail }
    | { type: 'trailLimit', stop: number, limit: number, trail: Trail };
}

/** Who decided and who executed, by the short code IB assigned to the
 * person or algo (8237, 8243, 8254, 8255). */
export interface Mifir {
  decision?: { person: string } | { algo: string }
  execution?: { person: string } | { algo: string }
}

/** ShortSaleExemptionReason (1688, 1689). IB rejects `aboveNbb`, accepts
 * `oddLot` only below one round lot, and `risklessPrincipal` and `vwap` only
 * on done-away orders. */
export type ExemptReason =
  | "unknown"
  | "incomingShortSaleExempt"
  | "aboveNbb"
  | "delayedDelivery"
  | "oddLot"
  | "domesticArbitrage"
  | "internationalArbitrage"
  | "underwriterOrSyndicate"
  | "risklessPrincipal"
  | "vwap"

/** How the shares of a US stock short sale are located: IB locates them,
 * the clearing broker on file lends them (6086=1), another broker lends
 * them (6086=2, 114=N, 5700=MPID), or the sale is short exempt (54=6, 1688). */
// prettier-ignore
export type ShortSale = { type: 'exempt', reason: ExemptReason } | { type: 'ibLocates' } | { type: 'clearingBroker' } | { type: 'otherBroker', mpid: string }

/** A condition of a conditional order (6222 ConditionType and the tags
 * after it). `conjunction` joins it with the next condition: `'a'` and,
 * `'o'` or. `isMore` triggers above (true) or below the value. Conditions
 * name their contract by `conId` (6123) and exchange `exch` (6124). IB's
 * FIX conditions are price, time, margin, execution and volume. */
// prettier-ignore
export type OrderCondition =
  | { type: 'price', conjunction: 'a' | 'o', isMore: boolean, price: number, conId: number, exch: string, /** 6127; see `TriggerMethod`. */ triggerMethod: number }
  | { type: 'time', conjunction: 'a' | 'o', isMore: boolean, /** `yyyymmdd hh:mm:ss` with a time zone, or UTC `yyyymmdd-hh:mm:ss`. */ time: string }
  | { type: 'margin', conjunction: 'a' | 'o', isMore: boolean, /** The margin cushion in percent. */ percent: number }
  | { type: 'execution', conjunction: 'a' | 'o', secType: string, exch: string, symbol: string }
  | { type: 'volume', conjunction: 'a' | 'o', isMore: boolean, volume: number, conId: number, exch: string }

/** BOX price improvement auction strategy (6173). */
export type AuctionStrategy = "match" | "improve" | "transparent"

/** Stop trigger method (6115). */
export type TriggerMethod = "doubleBidAsk" | "last" | "doubleLast" | "bidAsk" | "lastOrBidAsk"

/** SmartStrategy (6559), for accounts with unbundled commissions. */
export type SmartStrategy =
  | "highestRebate"
  | "primaryExchange"
  | "highestVolumeWithRebate"
  | "highestVolumeLowestFee"

/** Order capacity in OptionAcct (6122), which takes precedence over
 * `order.origin` (204) and `order.rule80A` (47). */
export type Capacity =
  | "customer"
  | "firm"
  | "marketMaker"
  | "brokerDealer"
  | "awayMarketMaker"
  | "specialistInUnderlying"
  | "jointBackOffice"

/** The firm side of an ISE facilitation or solicitation order (6281 to 6286,
 * 6390). IB needs FOK time in force and routes it to ISE only. */
export interface Facilitation {
  /** ClOrdID of the firm side (6281). */
  clOrdId: string
  clearingFirm?: string
  clearingAccount?: string
  /** `'O'` open or `'C'` close (6284). */
  openClose: string
  /** The firm's capacity (6285); `'customer'` makes a customer/customer cross. */
  capacity: Capacity
  /** Share of the order the firm takes, in percent (6286). */
  percentage?: number
  /** Solicitation instead of facilitation (6390); IB needs 500 or more. */
  solicitation?: boolean
}

/** IB order tags that have no field in the TWS `Order`, for
 * `orders.placeWith` and `orders.placeCombo`. */
export interface Extras {
  /** ClOrdID of the parent order (6107): bracket, auto-stop, pair trade and
   * delta-hedge children wait until it fills. Use `trade.clOrdId`. */
  parent?: string
  /** Where the decision maker is (142); IB requires it on futures. The
   * default is `connect({ senderLocationId })`. */
  senderLocationId?: string
  /** Pre-trade allocation (78/79/80) of a master account order. */
  allocations?: [account: string, quantity: number][]
  /** Allocate exactly, without IB's close-first logic (6806). */
  disableFaCloseFirst?: boolean
  /** Reject the whole allocation order if an account fails the credit check (6240). */
  strictPerAccountAllocation?: boolean
  /** Hedge order of the volatility order `parent` (6460). */
  deltaHedge?: boolean
  /** Currency conversion instead of FX trading (6707, CASH on IDEALPRO). */
  fxConversion?: boolean
  /** Bond prices include platform fees (6882). */
  useNetPrice?: boolean
  /** Avoid dark pools when SMART routing (6595). */
  noDarkPools?: boolean
  /** Stage the order in the TWS blotter instead of sending it (6406). */
  staged?: boolean
  smartStrategy?: SmartStrategy
  /** Deactivate an algo order at the close (6436); a modify activates it again. */
  deactivateOnClose?: boolean
  /** Volatility orders: `[yyyymmdd, value]` dividends (6458) and interest rates (6459). */
  dividendSchedule?: [date: string, value: number][]
  interestSchedule?: [date: string, value: number][]
  /** Volatility orders: reject when the volatility is this far through the
   * market, in percent (6467) or ticks (6468). */
  volatilityCapPercent?: number
  volatilityCapTicks?: number
  /** HKEX investor identification (8429 BCAN, 8431 CE number). */
  hkidr?: { shortCode: number; ceNumber?: string }
  /** SEHK odd lot that only closes a position (8229=CLOSEODD). */
  closeOddLot?: boolean
  capacity?: Capacity
  /** Symbol suffix (65), for sessions that IB sets up for `55=BRK 65=B`. */
  symbolSuffix?: string
  facilitation?: Facilitation
}

/** One leg of a combo for `orders.placeCombo`. */
export interface Leg {
  contract: Partial<Contract>
  side: Side
  ratio: number
  /** LegPositionEffect: `'O'` open (the default when empty) or `'C'` close. */
  openClose?: string
  /** A short stock leg (624=5 with 6215/6216, or 624=6 with 1689). */
  shortSale?: ShortSale
  /** Clearing firm of a stock leg (6680). */
  clearingFirm?: string
  /** The facilitation side of this leg of an ISE spread cross: position
   * effect (6396) and side (6401, opposite to the leg's side). */
  cross?: [openClose: string, side: Side]
}

/** The TWS wire order that IB's FIX tags are built from. The fields below
 * are the ones with a FIX meaning that no constructor or builder sets;
 * every other `Order` field of `ts/types.ts` is there too. */
export interface Order extends Omit<WireOrder, "competeAgainstBestOffset" | "conditions"> {
  /** OrderQty (38), with up to 4 decimals for fractional shares. */
  totalQuantity: number
  /** TimeInForce (59): `DAY`, `GTC`, `IOC`, `GTD`, `OPG`, `FOK`, `DTC`,
   * or minutes such as `p` for crypto. */
  tif: string
  /** CashOrderQty (152): an amount of money instead of a quantity. */
  cashQty: number
  /** A hidden order (111=0). */
  hidden: boolean
  /** The shown size of an iceberg order (111). */
  displaySize: number
  /** DiscretionaryAmt (388, 389). */
  discretionaryAmt: number
  /** PriceMgmtAlgo (8339); `null` leaves IB's default. */
  usePriceMgmtAlgo: unknown
  /** NotHeld (6287). */
  notHeld: boolean
  /** SweepToFill (6102). */
  sweepToFill: boolean
  /** ImbalanceOnly (6737). */
  imbalanceOnly: boolean
  /** IncludeOvernight (8534). */
  includeOvernight: boolean
  /** MinTradeQty (8415). */
  minTradeQty: number
  /** MinQty (110). */
  minQty: number
  /** ExpireTime (126) of a GTD order, `yyyymmdd-hh:mm:ss`. */
  goodTillDate: string
  /** EffectiveTime (168) of a good-after order. */
  goodAfterTime: string
  /** Allow fills outside regular trading hours (6205 ForceOnlyRTH=N). */
  outsideRth: boolean
  /** AllowPreOpen4RTH (6524). */
  allowPreOpen: boolean
  /** ProfessionalCustomer (6636). */
  professionalCustomer: boolean
  /** CustAccount (6207). */
  customerAccount: string
  /** CustomerOrFirm (204): 0 customer, 1 firm. */
  origin: number
  /** Rule80A (47). */
  rule80A: string
  /** OpenClose (77): `'O'` open or `'C'` close. */
  openClose: string
  /** ClearingFirm (439) of execution-only clearing. */
  settlingFirm: string
  /** ClearingAccount (440). */
  clearingAccount: string
  /** IB's order reference (6247). */
  orderRef: string
  /** Account (1); default the account of the connection. */
  account: string
  /** Set by `Order.pegToBest`: a price offset, `'upToMid'` when it may
   * compete up to the midpoint, or `null`. */
  competeAgainstBestOffset: number | "upToMid" | null
  /** The conditions that `order.conditions(...)` sets: the Rust field
   * `conditions`, which has another name here because the builder method
   * has that name. */
  orderConditions: OrderCondition[]
  /** Cancel the order (instead of submitting it) when the conditions are met. */
  conditionsCancelOrder: boolean
  /** Let the conditions trigger outside regular trading hours. */
  conditionsIgnoreRth: boolean
}

/** Build an order with the Rust constructor or builder `method`. */
const build = (method: string, order: Order | null, ...args: unknown[]): Order =>
  new Order(guard(() => native.fixOrder(method, order && toWire(order), args.map(toWire))))

/**
 * An order: TWS's order types (`Order.limit`), IB's FIX order types
 * (`Order.midpointPeg`, `Order.trailingStop`, ...) and builder methods for
 * IB's features (`algo`, `oca`, `conditions`, ...), each returning a new
 * order. Set the other fields on a copy: `new Order({ ...order, tif: 'GTC' })`.
 */
export class Order {
  /** `fields` are `Order` fields, or the wire form of an order. */
  constructor(fields: Partial<Order> | Json = {}) {
    const { conditions, ...rest } = { ...structuredClone(DEFAULTS.Order), ...fields }
    Object.assign(this, rest)
    // The wire form names the kind by condType.
    this.orderConditions = (rest.orderConditions ?? conditions).map((c: Json) =>
      "condType" in (c as object) ? fromTws<OrderCondition>("OrderCondition", c) : c,
    )
  }

  /** The wire form, which the Rust side reads. */
  toJSON(): Json {
    const { orderConditions, ...rest } = this
    return {
      ...rest,
      conditions: orderConditions.map((c, i) =>
        toTws("OrderCondition", c, `order.orderConditions[${i}]`),
      ),
    }
  }

  static market(side: Side, quantity: number): Order {
    return build("market", null, side, quantity)
  }
  static limit(side: Side, quantity: number, limit: number): Order {
    return build("limit", null, side, quantity, limit)
  }
  static stop(side: Side, quantity: number, stop: number): Order {
    return build("stop", null, side, quantity, stop)
  }
  static stopLimit(side: Side, quantity: number, limit: number, stop: number): Order {
    return build("stopLimit", null, side, quantity, limit, stop)
  }
  static marketOnClose(side: Side, quantity: number): Order {
    return build("marketOnClose", null, side, quantity)
  }
  static limitOnClose(side: Side, quantity: number, limit: number): Order {
    return build("limitOnClose", null, side, quantity, limit)
  }
  static marketIfTouched(side: Side, quantity: number, trigger: number): Order {
    return build("marketIfTouched", null, side, quantity, trigger)
  }
  static limitIfTouched(side: Side, quantity: number, trigger: number, limit: number): Order {
    return build("limitIfTouched", null, side, quantity, trigger, limit)
  }
  /** Primary peg: bid plus `offset` for a buy, ask minus `offset` for a sell. */
  static relative(side: Side, quantity: number, offset: number, limit: number): Order {
    return build("relative", null, side, quantity, offset, limit)
  }
  /** Pegged to the other side of the market (offer for a buy) by `offset`. */
  static marketPeg(side: Side, quantity: number, offset: number): Order {
    return build("marketPeg", null, side, quantity, offset)
  }
  static midpointPeg(side: Side, quantity: number, limit: number): Order {
    return build("midpointPeg", null, side, quantity, limit)
  }
  static passiveRelative(side: Side, quantity: number, offset: number, limit: number): Order {
    return build("passiveRelative", null, side, quantity, offset, limit)
  }
  static pegToBest(side: Side, quantity: number, limit: number, options: PegBest = {}): Order {
    return build("pegToBest", null, side, quantity, limit, options)
  }
  static pegToStock(side: Side, quantity: number, peg: PegToStock): Order {
    return build("pegToStock", null, side, quantity, peg)
  }
  static pegToBenchmark(side: Side, quantity: number, peg: PegToBenchmark): Order {
    return build("pegToBenchmark", null, side, quantity, peg)
  }
  static trailingStop(side: Side, quantity: number, trail: Trail): Order {
    return build("trailingStop", null, side, quantity, trail)
  }
  /** The limit is `limitOffset` from the stop price when the stop triggers. */
  static trailingStopLimit(
    side: Side,
    quantity: number,
    limit: number,
    trail: Trail,
    limitOffset: number,
  ): Order {
    return build("trailingStopLimit", null, side, quantity, limit, trail, limitOffset)
  }
  static snapToMarket(side: Side, quantity: number, offset: number): Order {
    return build("snapToMarket", null, side, quantity, offset)
  }
  static snapToMidpoint(side: Side, quantity: number, offset: number): Order {
    return build("snapToMidpoint", null, side, quantity, offset)
  }
  static midprice(side: Side, quantity: number, priceCap: number | null = null): Order {
    return build("midprice", null, side, quantity, priceCap)
  }
  static volatility(side: Side, quantity: number, volatility: Volatility): Order {
    return build("volatility", null, side, quantity, volatility)
  }

  algo(algo: Algo): Order {
    return build("algo", this, algo)
  }
  /** Submit the order when the conditions are met (or cancel it, with
   * `'cancel'`), also outside regular trading hours with `outsideRth`. */
  conditions(
    conditions: OrderCondition[],
    then: "submit" | "cancel" = "submit",
    outsideRth = false,
  ): Order {
    const wire = conditions.map((c, i) => toTws("OrderCondition", c, `conditions[${i}]`))
    return build("conditions", this, wire, then, outsideRth)
  }
  /** One cancels all: the group's other orders are cancelled or reduced
   * when one fills (583=`IBOCAGROUP <group>`, 6209). */
  oca(group: string, kind: OcaType): Order {
    return build("oca", this, group, kind)
  }
  adjustableStop(stop: AdjustableStop): Order {
    return build("adjustableStop", this, stop)
  }
  /** CME tags required on futures: manual (1028=Y) or automated entry, and
   * the operator (8089). */
  cme(manual: boolean, operator: string): Order {
    return build("cme", this, manual, operator)
  }
  mifir(mifir: Mifir): Order {
    return build("mifir", this, mifir)
  }
  shortSale(shortSale: ShortSale): Order {
    return build("shortSale", this, shortSale)
  }
  auction(strategy: AuctionStrategy): Order {
    return build("auction", this, strategy)
  }
  /** Child of a pair trade (6665=3, 6666); set `extras.parent` to the first
   * order's ClOrdID. */
  pairTrade(ratio: number): Order {
    return build("pairTrade", this, ratio)
  }
  trigger(method: TriggerMethod): Order {
    return build("trigger", this, method)
  }
  /** Rest `seconds` in the IBKR ATS before SMART routing (8405, with not held). */
  atsReroute(seconds: number): Order {
    return build("atsReroute", this, seconds)
  }
  /** SMART combo legs may fill apart (6248=1); IB requires it on stock-stock combos. */
  nonGuaranteed(): Order {
    return build("nonGuaranteed", this)
  }
}
