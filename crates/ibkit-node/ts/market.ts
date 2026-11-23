// Market data (quotes, order books, tick-by-tick data, five-second bars,
// option calculations) and historical data.
import { guard, guarded } from "./errors.js"
import type {
  Bar,
  BarSize,
  BarStreamOptions,
  Contract,
  DepthExchange,
  DepthOptions,
  Greeks,
  HistogramData,
  MarketData,
  OrderBook,
  Period,
  Quote,
  QuoteOptions,
  RealTimeBarOptions,
  Schedule,
  SnapshotOptions,
  TagValue,
  Tick,
  TickKind,
  TickOptions,
  WhatToShow,
} from "./models.js"
import type { ConnectionCore, Json, LatestStreamCore } from "./native.js"
import { call, fromWire, request, Subscription, toWire } from "./wire.js"

const toQuote = (wire: Json): Quote => {
  const q = fromWire(wire)
  return { ...q, mid: q.bid !== null && q.ask !== null ? (q.bid + q.ask) / 2 : null }
}

/** Market data. */
export class Market {
  constructor(private readonly core: ConnectionCore) {}

  /** One snapshot of `contract`'s quote. A TWS error (for example 354, no
   * market data permission) fails it with a `RequestError`. */
  async quote(contract: Partial<Contract>): Promise<Quote> {
    return toQuote(await guarded(this.core.request("quote", [toWire(contract)])))
  }

  /** One snapshot of `contract`'s quote with `options`: a regulatory
   * snapshot (`regulatory`; IB charges 0.01 USD for each one) and TWS's
   * market data options. */
  async quoteWith(contract: Partial<Contract>, options: SnapshotOptions = {}): Promise<Quote> {
    return toQuote(
      await guarded(this.core.request("quoteWith", [toWire(contract), toWire(options)])),
    )
  }

  /** Stream `contract`'s quote, with the extra data of `genericTicks` (only
   * that data, with `genericOnly`). One contract can have one open stream. */
  stream(contract: Partial<Contract>, options: QuoteOptions = {}): QuoteStream {
    return new QuoteStream(guard(() => this.core.stream(toWire(contract), toWire(options))))
  }

  /** Which market data TWS sends from now on. */
  setData(marketData: MarketData): void {
    call(this.core, "setData", marketData)
  }

  /** Stream `contract`'s order book: `rows` levels on each side (default 5),
   * of the contract's exchange or, with `smart`, of every exchange that
   * SMART routes to. */
  depth(contract: Partial<Contract>, options: DepthOptions = {}): DepthStream {
    return new DepthStream(guard(() => this.core.depth(toWire(contract), toWire(options))))
  }

  /** The exchanges that offer market depth. */
  depthExchanges(): Promise<DepthExchange[]> {
    return request(this.core, "depthExchanges")
  }

  /** Stream every trade, quote or midpoint change of `contract`, as TWS
   * sends them. `ignoreSize` leaves out bid/ask ticks that change only the
   * size; `historyTicks` (0 to 1000) sends that many of the last ticks first. */
  ticks(contract: Partial<Contract>, kind: TickKind, options: TickOptions = {}): TickStream {
    return new TickStream(guard(() => this.core.ticks(toWire(contract), kind, toWire(options))))
  }

  /** Stream five-second bars of `contract`: `'trades'` (the default),
   * `'midpoint'`, `'bid'` or `'ask'`, of all hours or, with `useRth`, of
   * regular trading hours. */
  bars(contract: Partial<Contract>, options: RealTimeBarOptions = {}): BarStream {
    return new BarStream(guard(() => this.core.bars(toWire(contract), toWire(options))))
  }

  /** The implied volatility and greeks of `option` at `optionPrice` when the
   * underlying is at `underlyingPrice`; `options` are TWS's
   * `impliedVolatilityOptions`. */
  impliedVolatility(
    option: Partial<Contract>,
    optionPrice: number,
    underlyingPrice: number,
    options: { options?: TagValue[] } = {},
  ): Promise<Greeks> {
    return request(
      this.core,
      "impliedVolatility",
      option,
      optionPrice,
      underlyingPrice,
      options.options ?? [],
    )
  }

  /** The price and greeks of `option` at `volatility` when the underlying
   * is at `underlyingPrice`; `options` are TWS's `optionPriceOptions`. */
  optionPrice(
    option: Partial<Contract>,
    volatility: number,
    underlyingPrice: number,
    options: { options?: TagValue[] } = {},
  ): Promise<Greeks> {
    return request(
      this.core,
      "optionPrice",
      option,
      volatility,
      underlyingPrice,
      options.options ?? [],
    )
  }
}

/** The quotes of one contract as they change. A reader that falls behind
 * gets the latest quote, not every one. */
export class QuoteStream extends Subscription<Quote> {
  constructor(protected override readonly core: LatestStreamCore) {
    super(core, toQuote)
  }

  /** The quote now, without waiting. */
  get latest(): Quote {
    return toQuote(this.core.latest())
  }

  get contract(): Contract {
    return this.latest.contract
  }

  /** Cancel the market data subscription; a waiting loop ends. */
  close(): void {
    this.core.close()
  }
}

/** The order book of one contract as it changes. A reader that falls behind
 * gets the book after every change that has arrived. */
export class DepthStream extends Subscription<OrderBook> {
  constructor(protected override readonly core: LatestStreamCore) {
    super(core)
  }

  /** The book now, without waiting. */
  get latest(): OrderBook {
    return fromWire(this.core.latest())
  }

  /** Cancel the market depth subscription; a waiting loop ends. */
  close(): void {
    this.core.close()
  }
}

/** Every tick of one tick-by-tick subscription, in order. */
export class TickStream extends Subscription<Tick> {
  /** Cancel the tick-by-tick subscription; a waiting loop ends. */
  close(): void {
    this.core.close()
  }
}

/** Bars as they come: five-second bars from `market.bars`, or historical
 * bars and their updates from `history.stream`. TWS updates the current
 * bar until it closes, so a bar with the time of the one before replaces it. */
export class BarStream extends Subscription<Bar> {
  /** Cancel the bar subscription; a waiting loop ends. */
  close(): void {
    this.core.close()
  }
}

/** Historical data. */
export class History {
  constructor(private readonly core: ConnectionCore) {}

  /** Bars of `contract` over `period`, ending at `end` (default now), of
   * `whatToShow` (default `'trades'`), of all hours or, with `useRth`, of
   * regular trading hours. */
  bars(
    contract: Partial<Contract>,
    period: Period,
    barSize: BarSize,
    options: {
      whatToShow?: WhatToShow
      end?: Date | null
      useRth?: boolean
      options?: TagValue[]
    } = {},
  ): Promise<Bar[]> {
    return request(this.core, "history.bars", contract, period, barSize, options)
  }

  /** Bars of `contract` over `period` up to now, then kept up to date: the
   * stream yields the bars, then each update. */
  stream(
    contract: Partial<Contract>,
    period: Period,
    barSize: BarSize,
    options: BarStreamOptions = {},
  ): BarStream {
    return new BarStream(
      guard(() =>
        this.core.historyStream(toWire(contract), toWire(period), barSize, toWire(options)),
      ),
    )
  }

  /** The trading sessions of `contract` over `period`, ending at `end`
   * (default now); with `useRth`, the regular trading hours only. */
  schedule(
    contract: Partial<Contract>,
    period: Period,
    options: { end?: Date | null; useRth?: boolean } = {},
  ): Promise<Schedule> {
    return request(this.core, "history.schedule", contract, period, options)
  }

  /** Up to `count` (1 to 1000, the default) ticks of `contract` before
   * `end` (default now), or from `start` on: trades (`'trades'`, as `last`
   * ticks), quotes (`'bidAsk'`) or midpoints (`'midpoint'`). */
  ticks(
    contract: Partial<Contract>,
    whatToShow: WhatToShow,
    options: {
      start?: Date | null
      end?: Date | null
      count?: number
      useRth?: boolean
      ignoreSize?: boolean
      options?: TagValue[]
    } = {},
  ): Promise<Tick[]> {
    return request(this.core, "history.ticks", contract, whatToShow, options)
  }

  /** The time of the earliest data of `whatToShow` (default `'trades'`)
   * that IB has for `contract`, of all hours or, with `useRth`, of regular
   * trading hours. */
  earliest(
    contract: Partial<Contract>,
    options: { whatToShow?: WhatToShow; useRth?: boolean } = {},
  ): Promise<Date> {
    return request(
      this.core,
      "earliest",
      contract,
      options.whatToShow ?? "trades",
      options.useRth ?? false,
    )
  }

  /** How many trades `contract` had at each price over `period` (days or
   * longer), ending now. */
  histogram(
    contract: Partial<Contract>,
    period: Period,
    options: { useRth?: boolean } = {},
  ): Promise<HistogramData[]> {
    return request(this.core, "histogram", contract, period, options.useRth ?? false)
  }
}
