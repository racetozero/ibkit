// End-to-end tests of market and historical data against the fake TWS
// server, with the scenarios of crates/ibkit/tests/client.rs and
// client_market.rs.
import { expect, test } from "bun:test"
import {
  Contract,
  InvalidArgumentError,
  MarketDataReroutedError,
  type OrderBook,
  Period,
  RequestError,
} from "../ts/index.js"
import { first, start, until, useTws } from "./fake_tws.js"

const t = useTws()
const utc = (iso: string) => new Date(`${iso}Z`)

// ---- quotes -------------------------------------------------------------------

test("quote returns a snapshot with null for absent values", async () => {
  const q = await t.ib.market.quote(Contract.stock("AAPL"))
  expect([q.bid, q.ask, q.last, q.volume]).toEqual([150.25, 150.5, 150.4, 12345])
  expect(q.mid).toBe(150.375)
  expect([q.open, q.close, q.greeks]).toEqual([null, null, null])
  expect(q.data).toBe("live")
  expect(q.time).toBeInstanceOf(Date)
})

test("quote fails with the TWS error", async () => {
  const quote = t.ib.market.quote(Contract.stock("NOPERM"))
  await expect(quote).rejects.toBeInstanceOf(RequestError)
  await expect(quote).rejects.toMatchObject({ code: 354 })
})

test("an option quote has the model greeks and the bid and ask volatility", async () => {
  const q = await t.ib.market.quote(Contract.stock("OPTQ"))
  expect(q.greeks).toEqual({
    impliedVol: 0.3,
    delta: 0.5,
    gamma: 0.05,
    vega: 0.12,
    theta: -0.03,
    optionPrice: 2.5,
    underlyingPrice: 150,
    dividendsPv: 0.1,
  })
  expect([q.bidImpliedVol, q.askImpliedVol, q.bboExchange]).toEqual([0.29, 0.31, "a6"])
})

test("a stream asks for the generic ticks and fills their fields", async () => {
  const genericTicks = [
    "optionVolume",
    "shortable",
    "historicalVolatility",
    "optionImpliedVolatility",
    "tradeCount",
    "markPrice",
  ] as const
  await using quotes = t.ib.market.stream(Contract.stock("GENT"), {
    genericTicks: [...genericTicks],
  })
  await until(() => t.requests("1").length === 1)
  expect(t.requests("1")[0]?.[16]).toBe("100,236,104,106,293,232")
  await until(() => quotes.latest.markPrice !== null)
  const q = quotes.latest
  expect([q.callVolume, q.putVolume, q.shortableShares]).toEqual([1000, 800, 50000])
  expect([q.historicalVol, q.impliedVol, q.tradeCount, q.futuresOpenInterest]).toEqual([
    0.25,
    0.3,
    12000,
    null,
  ])
})

test("a stream yields quotes and leaving the loop cancels it", async () => {
  const aapl = Contract.stock("AAPL")
  const quotes = t.ib.market.stream(aapl)
  for await (const q of quotes) {
    expect([q.bid, q.ask]).toEqual([150.25, 150.5])
    break
  }
  expect(quotes.latest.bid).toBe(150.25)
  expect(quotes.contract.symbol).toBe("AAPL")
  await until(() => t.requests("2").length === 1)
  // The contract can stream again.
  t.ib.market.stream(aapl).close()
})

test("a contract has one open stream, and disposing the stream cancels it", async () => {
  const aapl = Contract.stock("AAPL")
  {
    await using _quotes = t.ib.market.stream(aapl)
    expect(() => t.ib.market.stream(aapl)).toThrow(InvalidArgumentError)
    expect(t.requests("2").length).toBe(0)
  }
  await until(() => t.requests("2").length === 1)
})

test("close cancels a stream while a loop waits for the next quote", async () => {
  const aapl = Contract.stock("AAPL")
  const quotes = t.ib.market.stream(aapl)
  let received!: () => void
  const got = new Promise<void>((resolve) => {
    received = resolve
  })
  const loop = (async () => {
    let count = 0
    for await (const _ of quotes) if (++count === 1) received()
    return count
  })()
  await got
  // The fake server sends no more ticks, so the loop now waits in next().
  await Bun.sleep(50)
  quotes.close()
  // The subscription is gone when close returns.
  const again = t.ib.market.stream(aapl)
  expect(await loop).toBeGreaterThan(0)
  await until(() => t.requests("2").length === 1)
  again.close()
  await until(() => t.requests("2").length === 2)
})

test("a refused stream ends with the error", async () => {
  const quotes = t.ib.market.stream(Contract.stock("NOPERM"))
  const loop = (async () => {
    for await (const _ of quotes) {
    }
  })()
  await expect(loop).rejects.toMatchObject({ code: 354 })
})

test("setData sends the market data type", async () => {
  t.ib.market.setData("delayedFrozen")
  await until(() => t.requests("59").length === 1)
  expect(t.requests("59")[0]).toEqual(["59", "1", "4"])
})

// ---- depth --------------------------------------------------------------------

test("depth keeps the rows in place and cancels with the smart flag", async () => {
  const book = t.ib.market.depth(Contract.stock("BOOK"), { rows: 10, smart: true })
  await until(() => t.requests("10").length === 1)
  const req = t.requests("10")[0] ?? []
  expect([req[15], req[16]]).toEqual(["10", "1"])
  let last: OrderBook | undefined
  for await (const b of book) {
    last = b
    if (b.bids[1]?.size === 150) break
  }
  expect(last?.bids.map((l) => [l.price, l.size, l.exchange])).toEqual([
    [150.22, 50, "IEX"],
    [150.21, 150, "NSDQ"],
  ])
  expect(last?.asks.map((l) => [l.price, l.marketMaker])).toEqual([[150.5, null]])
  expect(book.latest).toEqual(last as OrderBook)
  await until(() => t.requests("11").length === 1)
  expect(t.requests("11")[0]?.slice(2, 4)).toEqual([req[2] as string, "1"])
})

test("depth error 317 clears the book and the stream goes on", async () => {
  await using book = t.ib.market.depth(Contract.stock("RESET"))
  let last: OrderBook | undefined
  for await (const b of book) {
    last = b
    if (b.asks.length === 1) break
  }
  expect(last?.bids).toEqual([])
  expect(last?.asks[0]?.price).toBe(150.5)
})

test("a refused depth stream ends with the error", async () => {
  const book = t.ib.market.depth(Contract.stock("NODEPTH"))
  await expect(first(book)).rejects.toMatchObject({ code: 309 })
})

test("depth exchanges have null for absent values", async () => {
  const exchanges = await t.ib.market.depthExchanges()
  expect(exchanges).toEqual([
    {
      exchange: "ISLAND",
      secType: "STK",
      listingExchange: null,
      serviceDataType: "Deep2",
      aggGroup: 1,
    },
    {
      exchange: "ARCA",
      secType: "STK",
      listingExchange: "NYSE",
      serviceDataType: "Deep",
      aggGroup: null,
    },
  ])
})

// ---- tick by tick, five-second bars and option calculations -----------------

test("ticks come typed in order and cancel when closed", async () => {
  const ticks = t.ib.market.ticks(Contract.stock("AAPL"), "allLast", { ignoreSize: true })
  await until(() => t.requests("97").length === 1)
  const req = t.requests("97")[0] ?? []
  expect(req.slice(14, 17)).toEqual(["AllLast", "0", "1"])
  const seen = []
  for await (const tick of ticks) {
    seen.push(tick)
    if (seen.length === 3) break
  }
  expect(seen[0]).toEqual({
    type: "last",
    time: new Date(1767225600 * 1000),
    price: 150.5,
    size: 100,
    exchange: "ISLAND",
    specialConditions: "",
    pastLimit: false,
    unreported: true,
  })
  expect(seen[1]).toMatchObject({
    type: "bidAsk",
    bid: 150.4,
    ask: 150.6,
    bidSize: 10,
    askSize: 20,
  })
  expect(seen[2]).toMatchObject({ type: "midPoint", price: 150.5 })
  await until(() => t.requests("98").length === 1)
  expect(t.requests("98")[0]?.[1]).toBe(req[1] as string)
})

test("a refused tick stream ends with the error", async () => {
  const ticks = t.ib.market.ticks(Contract.stock("NOTICKS"), "bidAsk")
  await expect(first(ticks)).rejects.toMatchObject({ code: 10190 })
})

test("five-second bars stream and cancel when disposed", async () => {
  {
    await using bars = t.ib.market.bars(Contract.stock("AAPL"))
    await until(() => t.requests("50").length === 1)
    expect(t.requests("50")[0]?.slice(15, 18)).toEqual(["5", "TRADES", "0"])
    expect(await first(bars)).toEqual({
      time: new Date(1767225600 * 1000),
      open: 1,
      high: 2,
      low: 0.5,
      close: 1.5,
      volume: 100,
      wap: 1.2,
      count: 10,
    })
  }
  await until(() => t.requests("51").length === 1)
})

test("midpoint bars have no volume, and bars refuse data TWS does not stream", async () => {
  await using bars = t.ib.market.bars(Contract.stock("MIDBARS"), {
    whatToShow: "midpoint",
    useRth: true,
  })
  await until(() => t.requests("50").length === 1)
  expect(t.requests("50")[0]?.slice(16, 18)).toEqual(["MIDPOINT", "1"])
  expect(await first(bars)).toMatchObject({ close: 150.2, volume: null, wap: null, count: null })
  expect(() => t.ib.market.bars(Contract.stock("AAPL"), { whatToShow: "bidAsk" })).toThrow(
    InvalidArgumentError,
  )
})

test("bars subscribe again after a bust event", async () => {
  await using bars = t.ib.market.bars(Contract.stock("BUST"))
  expect((await first(bars)).time).toEqual(new Date(1767225610 * 1000))
  const [before, again] = t.requests("50")
  expect(again?.[2]).toBe(before?.[2] as string)
})

test("implied volatility and option price give the greeks and end the calculation", async () => {
  const greeks = await t.ib.market.impliedVolatility(Contract.stock("OPTC"), 2.5, 150)
  expect([greeks.impliedVol, greeks.delta, greeks.dividendsPv]).toEqual([0.3, 0.5, null])
  expect(t.requests("54")[0]?.slice(15, 17)).toEqual(["2.5", "150"])
  await until(() => t.requests("56").length === 1)
  expect((await t.ib.market.optionPrice(Contract.stock("OPTC"), 0.3, 150)).optionPrice).toBe(2.5)
  await until(() => t.requests("57").length === 1)
  await expect(
    t.ib.market.impliedVolatility(Contract.stock("NOCALC"), 2.5, 150),
  ).rejects.toMatchObject({ code: 200 })
})

// ---- history ------------------------------------------------------------------

test("history bars build the TWS strings and give daily bars at midnight UTC", async () => {
  const end = utc("2026-01-05T21:00:00")
  const bars = await t.ib.history.bars(Contract.stock("AAPL"), Period.days(2), "day", {
    whatToShow: "adjustedLast",
    end,
    useRth: true,
  })
  expect(t.requests("20")[0]?.slice(15, 22)).toEqual([
    "20260105-21:00:00",
    "1 day",
    "2 D",
    "1",
    "ADJUSTED_LAST",
    "2",
    "0",
  ])
  expect(bars.map((b) => b.time)).toEqual([utc("2026-01-02T00:00:00"), utc("2026-01-05T00:00:00")])
  expect(bars[0]).toEqual({
    time: utc("2026-01-02T00:00:00"),
    open: 1,
    high: 2,
    low: 0.5,
    close: 1.5,
    volume: 100,
    wap: 1.2,
    count: 10,
  })
})

test("intraday bars have their time and null for absent values", async () => {
  const bars = await t.ib.history.bars(Contract.stock("INTRA"), Period.seconds(7200), "hour1")
  expect(t.requests("20")[0]?.slice(15, 20)).toEqual(["", "1 hour", "7200 S", "0", "TRADES"])
  expect(bars[0]).toMatchObject({
    time: utc("2026-01-01T00:00:00"),
    volume: null,
    wap: null,
    count: null,
  })
  expect(bars[1]?.volume).toBe(1000)
})

test("history bars fail with the TWS error, a period of 0 and a timeout", async () => {
  await expect(
    t.ib.history.bars(Contract.stock("NOHIST"), Period.days(1), "min1"),
  ).rejects.toMatchObject({ code: 162 })
  await expect(
    t.ib.history.bars(Contract.stock("AAPL"), Period.days(0), "min1"),
  ).rejects.toBeInstanceOf(InvalidArgumentError)
  const { tws, ib } = await start(178, { requestTimeout: 0.2 })
  await expect(
    ib.history.bars(Contract.stock("SLOW"), Period.days(1), "min1"),
  ).rejects.toMatchObject({ name: "TimeoutError" })
  await ib.close()
  tws.close()
})

test("a history stream yields the bars, then the updates, and close cancels it", async () => {
  const bars = t.ib.history.stream(Contract.stock("AAPL"), Period.days(2), "day")
  await until(() => t.requests("20").length === 1)
  const req = t.requests("20")[0] ?? []
  expect([req[15], req[21]]).toEqual(["", "1"])
  const seen: [string, number][] = []
  for await (const bar of bars) {
    seen.push([bar.time.toISOString().slice(0, 10), bar.close])
    if (seen.length === 4) break
  }
  expect(seen).toEqual([
    ["2026-01-02", 1.5],
    ["2026-01-05", 2],
    // The update of the current bar replaces it, then a new bar.
    ["2026-01-05", 2.2],
    ["2026-01-06", 2.3],
  ])
  await until(() => t.requests("25").length === 1)
  expect(t.requests("25")[0]?.[2]).toBe(req[1] as string)
})

test("a refused history stream ends with the error", async () => {
  const bars = t.ib.history.stream(Contract.stock("NOHIST"), Period.days(1), "min1")
  await expect(first(bars)).rejects.toMatchObject({ code: 162 })
})

test("schedule gives the sessions in UTC", async () => {
  const schedule = await t.ib.history.schedule(Contract.stock("SCHED"), Period.days(2), {
    useRth: true,
  })
  expect(t.requests("20")[0]?.slice(16, 20)).toEqual(["1 day", "2 D", "1", "SCHEDULE"])
  expect(schedule.timeZone).toBe("US/Eastern")
  expect(schedule.sessions[0]).toEqual({
    date: "2026-01-02",
    start: utc("2026-01-02T14:30:00"),
    end: utc("2026-01-02T21:00:00"),
  })
  expect(schedule.sessions.length).toBe(2)
})

test("earliest gives the time of the first data", async () => {
  expect(
    await t.ib.history.earliest(Contract.stock("EARLY"), { whatToShow: "midpoint", useRth: true }),
  ).toEqual(new Date(345479400 * 1000))
  expect(t.requests("87")[0]?.slice(15, 18)).toEqual(["1", "MIDPOINT", "2"])
})

test("histogram counts trades per price", async () => {
  expect(await t.ib.history.histogram(Contract.stock("HISTO"), Period.days(3))).toEqual([
    { price: 150, count: 100 },
    { price: 150.5, count: 200 },
  ])
  expect(t.requests("88")[0]?.slice(15, 17)).toEqual(["0", "3 days"])
  await expect(
    t.ib.history.histogram(Contract.stock("HISTO"), Period.seconds(60), { useRth: true }),
  ).rejects.toBeInstanceOf(InvalidArgumentError)
})

test("historical ticks are typed by whatToShow", async () => {
  const end = utc("2026-01-01T00:00:00")
  const trades = await t.ib.history.ticks(Contract.stock("TICKS"), "trades", { end, count: 2 })
  expect(t.requests("96")[0]?.slice(15, 21)).toEqual([
    "",
    "20260101-00:00:00",
    "2",
    "TRADES",
    "0",
    "0",
  ])
  expect(trades[1]).toMatchObject({
    type: "last",
    price: 150.6,
    size: 50,
    exchange: "ARCA",
    specialConditions: "I",
    unreported: true,
  })
  const quotes = await t.ib.history.ticks(Contract.stock("TICKS"), "bidAsk", {
    start: end,
    ignoreSize: true,
  })
  const req = t.requests("96")[1] ?? []
  expect([req[15], req[16], req[20]]).toEqual(["20260101-00:00:00", "", "1"])
  expect(quotes).toEqual([
    {
      type: "bidAsk",
      time: new Date(1767225600 * 1000),
      bid: 150.4,
      ask: 150.6,
      bidSize: 10,
      askSize: 20,
      bidPastLow: true,
      askPastHigh: false,
    },
  ])
  expect(await t.ib.history.ticks(Contract.stock("TICKS"), "midpoint")).toEqual([
    { type: "midPoint", time: new Date(1767225600 * 1000), price: 150.5 },
  ])
  await expect(
    t.ib.history.ticks(Contract.stock("TICKS"), "trades", { start: end, end }),
  ).rejects.toBeInstanceOf(InvalidArgumentError)
})

test("quoteWith sends a regulatory snapshot", async () => {
  const q = await t.ib.market.quoteWith(Contract.stock("AAPL"), { regulatory: true })
  expect([q.bid, q.ask]).toEqual([150.25, 150.5])
  // REQ_MKT_DATA: snapshot (field 17) and regulatory snapshot (field 18).
  expect(t.requests("1")[0]?.slice(17, 19)).toEqual(["1", "1"])
})

test("a rerouted CFD fails the quote with MarketDataReroutedError", async () => {
  const error = await t.ib.market.quote(Contract.stock("CFD")).catch((e: unknown) => e)
  expect(error).toBeInstanceOf(MarketDataReroutedError)
  expect(error).toMatchObject({ what: "market data", conId: 265598, exchange: "SMART" })
  expect((error as MarketDataReroutedError).contract).toContain("CFD")
})

test("a quote has the RT volume, the halt and the EFP of their ticks", async () => {
  await using quotes = t.ib.market.stream(Contract.stock("RTQ"), { genericTicks: ["rtVolume"] })
  await until(() => quotes.latest.bidEfp !== null)
  const q = quotes.latest
  expect(q.rtVolume).toEqual({
    price: 150.5,
    size: 100,
    time: new Date(1767225600000),
    totalVolume: 5000,
    vwap: 150.4,
    singleMarketMaker: true,
  })
  expect(q.halted).toBe("general")
  expect(q.bidEfp).toMatchObject({
    basisPoints: 12.5,
    impliedFuture: 150.2,
    holdDays: 30,
    futureLastTradeDate: "20260320",
  })
})
