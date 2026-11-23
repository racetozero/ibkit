// End-to-end tests of the FIX client API against a fake IB acceptor over
// TCP, with the scenarios of crates/ibkit-fix/tests/client.rs.
import { afterEach, beforeEach, expect, test } from "bun:test"
import { existsSync, rmSync } from "node:fs"
import { tmpdir } from "node:os"
import {
  AllocationRejectedError,
  CancelRejectedError,
  type Client,
  ConnectionError,
  Contract,
  connect,
  InvalidArgumentError,
  type Message,
  NotConnectedError,
  Order,
  OrderRejectedError,
} from "../ts/fix.js"
import { OrderRejectedError as BaseOrderRejectedError } from "../ts/errors.js"
import { type FakeFixCore, native } from "../ts/native.js"
import { first, until } from "./fake_tws.js"

type Fields = [number, string][]

let ib: FakeFixCore
let fix: Client

beforeEach(async () => {
  ib = await native.fakeFix()
  fix = await connect({ port: ib.port, senderCompId: "CLIENT", account: "U1", requestTimeout: 5 })
})

afterEach(async () => {
  fix.close()
  await ib.close()
})

/** The next application message from the client. */
async function next(): Promise<Message> {
  const m = await ib.next(5000)
  if (m === null) throw new Error("no message from the client within 5 s")
  return m
}

const get = (m: Message, tag: number) => m.fields.find(([t]) => t === tag)?.[1] ?? ""
const all = (m: Message, tag: number) => m.fields.filter(([t]) => t === tag).map(([, v]) => v)
const set = (fields: Fields, tag: number, value: unknown): Fields => {
  const out = fields.filter(([t]) => t !== tag)
  out.push([tag, String(value)])
  return out
}

const AAPL = { ...Contract.stock("AAPL"), primaryExchange: "NASDAQ" }

/** An ExecutionReport for `clOrdId` with ExecType 150 and OrdStatus 39. */
const report = (
  clOrdId: string,
  execType: string,
  ordStatus: string,
  cum: number,
  leaves: number,
): Fields => [
  [37, "IB1"],
  [11, clOrdId],
  [17, "0"],
  [20, "0"],
  [150, execType],
  [39, ordStatus],
  [55, "AAPL"],
  [54, "1"],
  [38, "100"],
  [14, String(cum)],
  [151, String(leaves)],
  [6, "0"],
  [32, "0"],
  [31, "0"],
]

function fill(
  clOrdId: string,
  execId: string,
  shares: number,
  price: number,
  cum: number,
  avg: number,
): Fields {
  const done = cum >= 100
  let m = report(clOrdId, done ? "2" : "1", done ? "2" : "1", cum, 100 - cum)
  m = set(set(set(set(m, 17, execId), 32, shares), 31, price), 6, avg)
  m.push([30, "NASDAQ"])
  return m
}

const cancelReject = (clOrdId: string, orig: string, responseTo: number, text: string): Fields => [
  [37, "IB1"],
  [11, clOrdId],
  [41, orig],
  [39, "0"],
  [102, "0"],
  [434, String(responseTo)],
  [58, text],
]

test("a placed order fills and is done", async () => {
  expect(fix.isConnected).toBe(true)
  expect(fix.account).toBe("U1")
  const trade = fix.orders.place(AAPL, Order.limit("buy", 100, 150))
  expect(trade.status).toBe("pendingSubmit")
  const d = await next()
  expect(d.msgType).toBe("D")
  expect([1, 54, 38, 40, 44].map((tag) => get(d, tag))).toEqual(["U1", "1", "100", "2", "150"])
  const id = get(d, 11)
  expect(trade.clOrdId).toBe(id)

  ib.send("8", report(id, "0", "0", 0, 100))
  ib.send("8", fill(id, "E1", 40, 150, 40, 150))
  ib.send("8", fill(id, "E2", 60, 150.5, 100, 150.3))
  expect(await trade.done({ signal: AbortSignal.timeout(5000) })).toBe("filled")
  expect([trade.filled, trade.remaining, trade.avgFillPrice, trade.orderId]).toEqual([
    100,
    0,
    150.3,
    "IB1",
  ])
  expect(trade.fills.map((f) => [f.execId, f.shares, f.price, f.market])).toEqual([
    ["E1", 40, 150, "NASDAQ"],
    ["E2", 60, 150.5, "NASDAQ"],
  ])
  expect(trade.reports.length).toBe(3)
  // Taken after the order is done, the updates replay its history and end.
  const seen: string[] = []
  for await (const u of trade.updates())
    seen.push(u.type === "status" ? u.status : u.type === "fill" ? u.fill.execId : u.type)
  expect(seen).toEqual(["submitted", "E1", "E2", "filled"])
  expect(fix.orders.open()).toEqual([])
})

test("a fill has the time of its TransactTime", async () => {
  const trade = fix.orders.place(AAPL, Order.limit("buy", 100, 150))
  const id = get(await next(), 11)
  ib.send("8", [...fill(id, "E1", 100, 150, 100, 150), [60, "20261123-14:30:05.250"]])
  expect(await trade.done()).toBe("filled")
  const time = new Date("2026-11-23T14:30:05.250Z")
  expect(trade.fills[0]?.time).toEqual(time)
  const fills = []
  for await (const update of trade.updates())
    if (update.type === "fill") fills.push(update.fill.time)
  expect(fills).toEqual([time])
})

test("a rejected order fails done with IB’s reason", async () => {
  const trade = fix.orders.place(AAPL, Order.limit("buy", 100, 150))
  const id = get(await next(), 11)
  ib.send("8", [...report(id, "8", "8", 0, 0), [103, "1"], [58, "Unknown contract"]])
  const error = await trade.done().catch((e: unknown) => e)
  expect(error).toBeInstanceOf(OrderRejectedError)
  // The FIX class derives from the base class of the TWS and FIX rejections.
  expect(error).toBeInstanceOf(BaseOrderRejectedError)
  expect(error).toMatchObject({ clOrdId: id, code: 1, reason: "Unknown contract" })
  expect(trade.status).toBe("cancelled")
})

test("modify chains ClOrdIDs, and cancel rejects fail the call", async () => {
  const trade = fix.orders.place(AAPL, Order.limit("buy", 100, 150))
  const firstId = get(await next(), 11)
  ib.send("8", report(firstId, "0", "0", 0, 100))
  await until(() => trade.status === "submitted")

  // An accepted modify moves the order to the new ClOrdID.
  const modify = trade.modify({ lmtPrice: 151 })
  const g = await next()
  expect([g.msgType, get(g, 41), get(g, 44)]).toEqual(["G", firstId, "151"])
  const second = get(g, 11)
  ib.send("8", [...report(second, "5", "5", 0, 100), [41, firstId]])
  await modify
  expect([trade.clOrdId, trade.order.lmtPrice]).toEqual([second, 151])

  // A refused modify fails the call and leaves the order as it was.
  const refused = trade.modify({ lmtPrice: 152 })
  const g2 = await next()
  ib.send("9", cancelReject(get(g2, 11), second, 2, "Invalid modification"))
  const error = await refused.catch((e: unknown) => e)
  expect(error).toBeInstanceOf(CancelRejectedError)
  expect(error).toMatchObject({ request: "modify", reason: "Invalid modification", code: 0 })
  expect([trade.clOrdId, trade.order.lmtPrice]).toEqual([second, 151])

  // Pause: a modify with 6521=1, then resume.
  const pause = trade.pause()
  const p = await next()
  expect(get(p, 6521)).toBe("1")
  ib.send("8", report(get(p, 11), "0", "0", 0, 100))
  await pause
  expect(trade.order.deactivate).toBe(true)
  const resume = trade.resume()
  const r = await next()
  ib.send("8", report(get(r, 11), "0", "0", 0, 100))
  await resume
  expect(trade.order.deactivate).toBe(false)

  // A refused cancel fails the call; the order keeps working.
  const cancel = trade.cancel()
  const f = await next()
  expect([f.msgType, get(f, 1), get(f, 54), get(f, 38)]).toEqual(["F", "U1", "1", "100"])
  ib.send("9", cancelReject(get(f, 11), trade.clOrdId, 1, "Order in pending state"))
  await expect(cancel).rejects.toMatchObject({ request: "cancel" })
  expect(trade.status).toBe("submitted")

  const cancelled = trade.cancel()
  const f2 = await next()
  ib.send("8", report(get(f2, 11), "4", "4", 0, 0))
  await cancelled
  expect(await trade.done()).toBe("cancelled")
  expect(trade.clOrdIds.length).toBe(7)
})

test("status lists every open order and refresh asks for one", async () => {
  const trade = fix.orders.place(AAPL, Order.limit("buy", 100, 150))
  const id = get(await next(), 11)
  ib.send("8", report(id, "0", "0", 0, 100))

  const status = fix.orders.status()
  const h = await next()
  expect([h.msgType, get(h, 1), get(h, 11)]).toEqual(["H", "U1", "*"])
  ib.send("8", set(report(id, "0", "0", 0, 100), 20, 3))
  // An order placed in TWS, which this client has not seen.
  let other = set(set(set(set(report("TWS7", "0", "0", 0, 5), 20, 3), 55, "MSFT"), 54, 2), 38, 5)
  other = [...other, [40, "2"], [44, "300"], [15, "USD"], [100, "SMART"]]
  ib.send("8", other)
  ib.send("8", set(report("*", "0", "0", 0, 0), 20, 3))
  const open = await status
  expect(open.map((t) => t.clOrdId)).toEqual([id, "TWS7"])
  const tws = open[1]
  expect([
    tws?.contract.symbol,
    tws?.order.action,
    tws?.order.orderType,
    tws?.order.lmtPrice,
    tws?.status,
  ]).toEqual(["MSFT", "SELL", "LMT", 300, "submitted"])

  const refresh = trade.refresh()
  const h2 = await next()
  expect(get(h2, 11)).toBe(id)
  ib.send("8", set(fill(id, "0", 0, 0, 20, 150), 20, 3))
  expect(await refresh).toBe("submitted")
  expect([trade.filled, trade.fills]).toEqual([20, []])
})

test("reports and messages stream what IB sends", async () => {
  const reports = fix.reports()
  const messages = fix.messages()
  ib.send("8", report("TWSMOD", "D", "5", 20, 80))
  const r = await first(reports)
  expect([r.clOrdId, r.ordStatus, r.cumQty, r.whatIf.initMargin]).toEqual(["TWSMOD", "5", 20, null])
  const m = await first(messages)
  expect([m.msgType, m.fields.find(([tag]) => tag === 11)?.[1]]).toEqual(["8", "TWSMOD"])
  reports.close()
  messages.close()
})

test("a combo is placed, modified and cancelled", async () => {
  const option = (strike: number) => ({
    ...Contract.option("AAPL", "20261218", strike, "C"),
    multiplier: "100",
  })
  const combo = { ...Contract.stock("AAPL"), secType: "BAG" }
  const legs = [
    { contract: option(200), side: "buy" as const, ratio: 1 },
    { contract: option(210), side: "sell" as const, ratio: 1 },
  ]
  const trade = fix.orders.placeCombo(combo, legs, Order.limit("buy", 1, 0.8))
  const ab = await next()
  expect([ab.msgType, get(ab, 555), all(ab, 624)]).toEqual(["AB", "2", ["1", "2"]])
  const id = get(ab, 11)
  ib.send("8", [...report(id, "0", "0", 0, 1), [442, "3"]])
  await until(() => trade.status === "submitted")

  const modify = trade.modify({ totalQuantity: 2 })
  const ac = await next()
  expect([ac.msgType, get(ac, 41), get(ac, 38)]).toEqual(["AC", id, "2"])
  ib.send("8", report(get(ac, 11), "5", "5", 0, 2))
  await modify

  // A leg fill (442=2) is a fill of the trade, not of the combo's quantity.
  ib.send("8", [...fill(get(ac, 11), "L1", 1, 5, 1, 5), [442, "2"], [654, "1"]])
  await until(() => trade.fills.length === 1)
  const cancel = trade.cancel()
  const f = await next()
  expect([f.msgType, get(f, 167)]).toEqual(["F", "MULTILEG"])
  ib.send("8", report(get(f, 11), "4", "4", 0, 0))
  await cancel
  expect([trade.fills[0]?.leg, trade.filled]).toEqual(["1", 0])
})

test("preview returns the margin and commission without a trade", async () => {
  const preview = fix.orders.preview(AAPL, Order.limit("buy", 100, 150))
  const d = await next()
  expect(get(d, 6091)).toBe("1")
  ib.send("8", [
    ...set(report(get(d, 11), "A", "A", 0, 100), 20, 3),
    [6091, "1"],
    [6092, "21603.94"],
    [6093, "11571.19"],
    [6094, "6000329.05"],
    [8130, "USD"],
    [6379, "0.1"],
    [6380, "0.3"],
    [6381, "USD"],
  ])
  const w = await preview
  expect([
    w.initMargin,
    w.maintMargin,
    w.minCommission,
    w.maxCommission,
    w.commissionCurrency,
  ]).toEqual([21603.94, 11571.19, 0.1, 0.3, "USD"])
  // A text that IB did not send is empty; a number is null.
  expect([w.warningText, w.marketPrice]).toEqual(["", null])
  expect(fix.orders.open()).toEqual([])

  const rejected = fix.orders.preview(AAPL, Order.limit("buy", 1e9, 150))
  const d2 = await next()
  ib.send("8", [...report(get(d2, 11), "8", "8", 0, 0), [58, "Over credit limit"]])
  await expect(rejected).rejects.toMatchObject({
    name: "FixOrderRejectedError",
    reason: "Over credit limit",
  })
})

test("an allocation waits for its ack, and later acks stream", async () => {
  const acks = fix.allocations.acks()
  const allocation = {
    contract: AAPL,
    action: "BUY",
    quantity: 2,
    avgPrice: 2.535,
    tradeDate: "20261123",
    brokers: [
      ["U234567", 1],
      ["U345678", 1],
    ] as [string, number][],
  }
  const ack = (allocId: string, status: number): Fields => [
    [70, allocId],
    [75, "20261123"],
    [87, String(status)],
  ]
  const sent = fix.allocations.send(allocation)
  const j = await next()
  expect([j.msgType, get(j, 71), get(j, 53), get(j, 78), get(j, 1)]).toEqual([
    "J",
    "0",
    "2",
    "2",
    "U1",
  ])
  const id = get(j, 70)
  ib.send("P", ack(id, 3))
  expect(await sent).toMatchObject({ allocId: id, allocStatus: "3", status: "received" })
  ib.send("P", ack(id, 0))
  expect((await first(acks)).status).toBe("received")
  expect((await first(acks)).status).toBe("accepted")

  const replaced = fix.allocations.replace(id, allocation)
  const j2 = await next()
  expect([get(j2, 71), get(j2, 72)]).toEqual(["1", id])
  ib.send("P", [...ack(get(j2, 70), 1), [88, "7"], [58, "after the deadline"]])
  const error = await replaced.catch((e: unknown) => e)
  expect(error).toBeInstanceOf(AllocationRejectedError)
  expect(error).toMatchObject({ code: 7, reason: "after the deadline" })

  const cancelled = fix.allocations.cancel(id, allocation)
  const j3 = await next()
  expect(get(j3, 71)).toBe("2")
  ib.send("P", ack(get(j3, 70), 3))
  await cancelled
  acks.close()
})

test("bulletins stream typed, and end when the session closes", async () => {
  const bulletins = fix.bulletins()
  for (const [urgency, text] of [
    ["1", "Exchange halted"],
    ["2", "Maintenance tonight"],
  ] as const) {
    ib.send("B", [
      [61, urgency],
      [148, text],
      [6143, "42"],
      [207, "ALL"],
    ])
  }
  expect(await first(bulletins)).toEqual({
    headline: "Exchange halted",
    dailyNewId: "42",
    urgency: "flash",
    exchange: "ALL",
  })
  expect((await first(bulletins)).urgency).toBe("background")
  fix.close()
  const rest = []
  for await (const b of bulletins) rest.push(b)
  expect(rest).toEqual([])
})

test("exercise sends the exercise tags", async () => {
  const option = Contract.option("AAPL", "20261218", 200, "C")
  const trade = fix.orders.exercise(option, Order.market("sell", 1), "exercise", true)
  const d = await next()
  expect([get(d, 6809), get(d, 8012)]).toEqual(["1", "1"])
  ib.send("8", [
    ...set(set(report(get(d, 11), "2", "2", 1, 0), 17, "X1"), 32, 1),
    [30, "OCC"],
    [6809, "1"],
  ])
  expect(await trade.done()).toBe("filled")
  expect(trade.fills[0]?.market).toBe("OCC")
})

test("order builders lower IB’s order types and features into the order", async () => {
  const order = Order.midpointPeg("buy", 100, 150)
    .algo({ type: "vwap", maxPctVol: 0.1, noTakeLiq: true })
    .oca("group1", "reduceWithBlock")
    .shortSale({ type: "otherBroker", mpid: "ABCD" })
  expect([
    order.orderType,
    order.lmtPrice,
    order.algoStrategy,
    order.ocaGroup,
    order.ocaType,
    order.action,
  ]).toEqual(["PEG MID", 150, "Vwap", "group1", 2, "SSHORT"])
  expect(order.algoParams).toEqual([
    { tag: "maxPctVol", value: "0.1" },
    { tag: "noTakeLiq", value: "1" },
  ])
  // Peg to best may compete up to the midpoint, which crosses as 'upToMid'.
  const best = Order.pegToBest("buy", 100, 150, { competeAgainstBestOffset: "upToMid" })
  expect(best.competeAgainstBestOffset).toBe("upToMid")
  const trade = fix.orders.placeWith(AAPL, best, {
    noDarkPools: true,
    smartStrategy: "primaryExchange",
  })
  const d = await next()
  expect([get(d, 40), get(d, 8412), get(d, 6595), get(d, 6559)]).toEqual([
    "E2M",
    "UpToMid",
    "1",
    "2",
  ])
  expect(trade.order.competeAgainstBestOffset).toBe("upToMid")
  expect(Order.trailingStop("sell", 10, { percent: 2 }).trailingPercent).toBe(2)
  expect(() => Order.limit("hold" as "buy", 1, 1)).toThrow("Argument 1 of limit is not valid")
})

test("send sends any application message", async () => {
  fix.send({
    msgType: "H",
    fields: [
      [11, "*"],
      [1, "U1"],
    ],
  })
  const h = await next()
  expect([h.msgType, get(h, 11)]).toEqual(["H", "*"])
})

test("done fails with ConnectionError when the session ends first, and the client says it is not connected", async () => {
  const trade = fix.orders.place(AAPL, Order.limit("buy", 100, 150))
  await next()
  const done = trade.done()
  await ib.dropConnection()
  await expect(done).rejects.toBeInstanceOf(ConnectionError)
  expect(fix.isConnected).toBe(false)
  expect(() => fix.orders.place(AAPL, Order.limit("buy", 1, 1))).toThrow(NotConnectedError)
})

test("reconnect logs on again after a drop and the client works on", async () => {
  // The fake acceptor serves one session at a time, and a new one has new
  // sequence numbers.
  fix.close()
  await ib.dropConnection()
  const options = {
    port: ib.port,
    senderCompId: "CLIENT",
    account: "U1",
    reconnect: 0.05,
    resetOnLogon: true,
    requestTimeout: 5,
  }
  await using again = await connect(options)
  await ib.dropConnection()
  await Bun.sleep(300)
  await until(() => again.isConnected)
  const trade = again.orders.place(AAPL, Order.market("buy", 1))
  const d = await next()
  ib.send("8", report(get(d, 11), "0", "0", 0, 1))
  await until(() => trade.status === "submitted")
})

test("connect takes more Logon fields and no latency check; close ends the session at once", async () => {
  fix.close()
  expect(fix.isConnected).toBe(false)
  await ib.dropConnection()
  await using other = await connect({
    port: ib.port,
    senderCompId: "CLIENT",
    account: "U1",
    logonFields: [[553, "user"]],
    maxLatency: null,
  })
  expect(other.isConnected).toBe(true)
  await expect(
    connect({ port: ib.port, senderCompId: "CLIENT", account: "U1", maxLatency: 0 }),
  ).rejects.toThrow("maxLatency is 0")
})

test("connect says what is wrong", async () => {
  await expect(
    connect({ port: ib.port, senderCompId: "CLIENT", account: "U1", heartbeat: 0 }),
  ).rejects.toThrow("heartbeat is 0")
  await expect(connect({ port: ib.port, senderCompId: "CLIENT", account: "" })).rejects.toThrow(
    "no account",
  )
  await expect(
    connect({ port: 1, senderCompId: "CLIENT", account: "U1", timeout: 1 }),
  ).rejects.toBeInstanceOf(ConnectionError)
})

test("every constructor and builder lowers into the order fields", () => {
  const b = Order.limit("buy", 100, 150)
  // [order, the fields it must have]
  // prettier-ignore
  const cases: [Order, Record<string, unknown>][] = [
    [Order.market('buy', 1), { action: 'BUY', totalQuantity: 1, orderType: 'MKT' }],
    [Order.stop('sell', 1, 9), { action: 'SELL', orderType: 'STP', auxPrice: 9 }],
    [Order.stopLimit('sell', 1, 10, 9), { orderType: 'STP LMT', lmtPrice: 10, auxPrice: 9 }],
    [Order.marketOnClose('buy', 1), { orderType: 'MOC' }],
    [Order.limitOnClose('buy', 1, 10), { orderType: 'LOC', lmtPrice: 10 }],
    [Order.marketIfTouched('buy', 1, 9), { orderType: 'MIT', auxPrice: 9 }],
    [Order.limitIfTouched('buy', 1, 9, 10), { orderType: 'LIT', auxPrice: 9, lmtPrice: 10 }],
    [Order.relative('buy', 1, 0.05, 10), { orderType: 'REL', auxPrice: 0.05, lmtPrice: 10 }],
    [Order.marketPeg('buy', 1, 0.05), { orderType: 'PEG MKT', auxPrice: 0.05 }],
    [Order.passiveRelative('buy', 1, 0.05, 10), { orderType: 'PASSV REL', auxPrice: 0.05, lmtPrice: 10 }],
    [Order.pegToBest('buy', 1, 10, { minCompeteSize: 200, competeAgainstBestOffset: 0.02, evenMidOffset: 0.01, oddMidOffset: 0.03 }),
      { orderType: 'PEG BEST', minCompeteSize: 200, competeAgainstBestOffset: 0.02, midOffsetAtWhole: 0.01, midOffsetAtHalf: 0.03 }],
    [Order.pegToStock('buy', 1, { startingPrice: 2, referencePrice: 150, delta: 50, range: [140, 160] }),
      { orderType: 'PEG STK', startingPrice: 2, stockRefPrice: 150, delta: 50, stockRangeLower: 140, stockRangeUpper: 160 }],
    [Order.pegToBenchmark('buy', 1, { startingPrice: 2, referencePrice: 150, change: { amount: 0.1, perReferenceChange: 1, decrease: true } }),
      { orderType: 'PEG BENCH', lmtPrice: 2, stockRefPrice: 150, peggedChangeAmount: 0.1, referenceChangeAmount: 1, isPeggedChangeAmountDecrease: true }],
    [Order.trailingStop('sell', 1, { amount: 0.5 }), { orderType: 'TRAIL', auxPrice: 0.5 }],
    [Order.trailingStopLimit('sell', 1, 99, { amount: 0.5 }, 0.1), { orderType: 'TRAIL LIMIT', lmtPrice: 99, auxPrice: 0.5, lmtPriceOffset: 0.1 }],
    [Order.snapToMarket('buy', 1, 0.01), { orderType: 'SNAP MKT', auxPrice: 0.01 }],
    [Order.snapToMidpoint('buy', 1, 0.01), { orderType: 'SNAP MID', auxPrice: 0.01 }],
    [Order.midprice('buy', 1, 151), { orderType: 'MIDPRICE', lmtPrice: 151 }],
    [Order.volatility('buy', 1, { percent: 30, period: 'annual', reference: 'bidOrAsk', hedge: 'limit', continuousUpdate: true, underlyingRange: [1, 2] }),
      { orderType: 'VOL', volatility: 30, volatilityType: 2, referencePriceType: 2, deltaNeutralOrderType: 'LMT', continuousUpdate: true, stockRangeLower: 1 }],
    [b.oca('g', 'cancelWithBlock'), { ocaGroup: 'g', ocaType: 1 }],
    [b.adjustableStop({ trigger: 140, adjusted: { type: 'trailLimit', stop: 139, limit: 138, trail: { percent: 1 } } }),
      { triggerPrice: 140, adjustedOrderType: 'TRAIL LIMIT', adjustedStopPrice: 139, adjustedStopLimitPrice: 138, adjustedTrailingAmount: 1, adjustableTrailingUnit: 1 }],
    [b.adjustableStop({ trigger: 140, adjusted: { type: 'stop', stop: 139 } }), { adjustedOrderType: 'STP', adjustedStopPrice: 139 }],
    [b.cme(true, 'op1'), { manualOrderIndicator: 1, extOperator: 'op1' }],
    [b.mifir({ decision: { person: 'P1' }, execution: { algo: 'A1' } }), { mifid2DecisionMaker: 'P1', mifid2ExecutionAlgo: 'A1' }],
    [b.shortSale({ type: 'exempt', reason: 'oddLot' }), { action: 'SSHORT', exemptCode: 4 }],
    [b.shortSale({ type: 'clearingBroker' }), { action: 'SSHORT', shortSaleSlot: 1 }],
    [b.shortSale({ type: 'otherBroker', mpid: 'ABCD' }), { shortSaleSlot: 2, designatedLocation: 'ABCD' }],
    [b.auction('improve'), { auctionStrategy: 2 }],
    [b.pairTrade(1.5), { hedgeType: 'P', hedgeParam: '1.5' }],
    [b.trigger('lastOrBidAsk'), { triggerMethod: 7 }],
    [b.atsReroute(30), { postToAts: 30, notHeld: true }],
    [b.nonGuaranteed(), { smartComboRoutingParams: [{ tag: 'NonGuaranteed', value: '1' }] }],
  ]
  for (const [order, fields] of cases) expect(order).toMatchObject(fields)
  expect(Order.midprice("buy", 1).lmtPrice).toBe(b.auxPrice)
  expect(new Order({ ...b, tif: "GTC" })).toMatchObject({ tif: "GTC", lmtPrice: 150 })
})

test("every algo lowers into its strategy and parameters", () => {
  const window = { start: "09:30:00 US/Eastern", end: "16:00:00 US/Eastern", allowPastEnd: true }
  const params = (order: Order) => [
    order.algoStrategy,
    Object.fromEntries(order.algoParams.map((p) => [p.tag, p.value])),
  ]
  const b = Order.limit("buy", 100, 150)
  // prettier-ignore
  expect([
    params(b.algo({ type: 'vwap', maxPctVol: 0.1, window, noTakeLiq: true, optOutClosingAuction: true })),
    params(b.algo({ type: 'pctVol', pctVol: 0.2, includeBlockTrades: true })),
    params(b.algo({ type: 'arrivalPx', maxPctVol: 0.1, riskAversion: 'getDone', forceCompletion: true })),
    params(b.algo({ type: 'twap', window })),
    params(b.algo({ type: 'darkIce', displaySize: 10 })),
    params(b.algo({ type: 'accumulateDistribute', componentSize: 5, timeBetweenOrders: 30, randomizeTime: true, randomizeSize: true, catchUp: true, waitForFill: true })),
    params(b.algo({ type: 'adaptive', priority: 'patient' })),
    params(b.algo({ type: 'closePx', maxPctVol: 0.1, riskAversion: 'neutral', start: '15:00:00 US/Eastern' })),
    params(b.algo({ type: 'minImpact', maxPctVol: 0.1 })),
    params(b.algo({ type: 'balanceImpactRisk', maxPctVol: 0.1, riskAversion: 'passive', forceCompletion: true })),
  ]).toEqual([
    ['Vwap', { maxPctVol: '0.1', startTime: window.start, endTime: window.end, allowPastEndTime: '1', noTakeLiq: '1', optOutClosingAuction: '1' }],
    ['PctVol', { pctVol: '0.2', includeBlockTrades: '1' }],
    ['ArrivalPx', { maxPctVol: '0.1', riskAversion: 'GetDon', forceCompletion: '1' }],
    ['Twap', { startTime: window.start, endTime: window.end, allowPastEndTime: '1' }],
    ['DarkIce', { displaySize: '10' }],
    ['AD', { componentSize: '5', timeBetweenOrders: '30', randomizeTime20: '1', randomizeSize55: '1', catchUp: '1', waitForFill: '1' }],
    ['Adaptive', { adaptivePriority: 'Patient' }],
    ['ClosePx', { maxPctVol: '0.1', riskAversion: 'Neut', startTime: '15:00:00 US/Eastern' }],
    ['MinImpact', { maxPctVol: '0.1' }],
    ['BalanceImpactRisk', { maxPctVol: '0.1', riskAversion: 'Pass', forceCompletion: '1' }],
  ])
  expect(() => b.algo({ type: "twice" } as never)).toThrow("Argument 1 of algo is not valid")
})

test("a conditional order sends the condition tags", async () => {
  const order = Order.limit("buy", 100, 150).conditions(
    [
      {
        type: "price",
        conjunction: "a",
        isMore: true,
        price: 200,
        conId: 265598,
        exch: "SMART",
        triggerMethod: 2,
      },
      { type: "margin", conjunction: "a", isMore: false, percent: 30 },
    ],
    "cancel",
    true,
  )
  expect([
    order.orderConditions.length,
    order.conditionsCancelOrder,
    order.conditionsIgnoreRth,
  ]).toEqual([2, true, true])
  const trade = fix.orders.place(AAPL, order)
  const d = await next()
  expect([get(d, 6136), get(d, 6128), get(d, 6579)]).toEqual(["2", "1", "1"])
  expect([
    all(d, 6222),
    get(d, 6123),
    get(d, 6125),
    get(d, 6127),
    get(d, 6245),
    all(d, 6126),
  ]).toEqual([["1", "4"], "265598", "200", "2", "30", [">=", "<="]])
  expect(trade.order.orderConditions).toEqual(order.orderConditions)
})

test("placeWith sends the IB tags of the extras", async () => {
  const extras = {
    parent: "P1",
    senderLocationId: "US,NY",
    allocations: [
      ["U2", 60],
      ["U3", 40],
    ] as [string, number][],
    disableFaCloseFirst: true,
    strictPerAccountAllocation: true,
    deltaHedge: true,
    fxConversion: true,
    useNetPrice: true,
    noDarkPools: true,
    staged: true,
    smartStrategy: "highestRebate" as const,
    deactivateOnClose: true,
    dividendSchedule: [["20261218", 0.5]] as [string, number][],
    interestSchedule: [["20261218", 4.5]] as [string, number][],
    volatilityCapPercent: 5,
    volatilityCapTicks: 2,
    hkidr: { shortCode: 123, ceNumber: "CE1" },
    closeOddLot: true,
    capacity: "firm" as const,
    symbolSuffix: "B",
    facilitation: {
      clOrdId: "X1",
      openClose: "O",
      capacity: "brokerDealer" as const,
      percentage: 40,
      solicitation: true,
    },
  }
  fix.orders.placeWith(AAPL, Order.limit("buy", 100, 150), extras)
  const d = await next()
  // prettier-ignore
  const expected: [number, string][] = [
    [6107, 'P1'], [142, 'US,NY'], [78, '2'], [6806, '1'], [6240, '1'], [6460, '1'], [6707, '1'], [6882, '1'],
    [6595, '1'], [6406, '1'], [6559, '1'], [6436, '1'], [6458, '20261218/0.5'], [6459, '20261218/4.5'],
    [6467, '5'], [6468, '2'], [8429, '123'], [8431, 'CE1'], [8229, 'CLOSEODD'], [6122, 'f'], [65, 'B'],
    [6281, 'X1'], [6284, 'O'], [6285, 'b'], [6286, '40'], [6390, 'SOLIC'],
  ]
  expect(expected.map(([tag]) => [tag, get(d, tag)])).toEqual(expected)
  expect([all(d, 79), all(d, 80)]).toEqual([
    ["U2", "U3"],
    ["60", "40"],
  ])
})

test("combo legs send their short sale, clearing firm and cross tags", async () => {
  const option = (strike: number) => ({
    ...Contract.option("AAPL", "20261218", strike, "C"),
    multiplier: "100",
  })
  const stock = { ...Contract.stock("AAPL"), conId: 265598 }
  const combo = { ...Contract.stock("AAPL"), secType: "BAG" }
  // IB needs the stock leg last.
  const legs = [
    {
      contract: option(200),
      side: "buy" as const,
      ratio: 1,
      cross: ["O", "sell"] as [string, "buy" | "sell"],
    },
    {
      contract: stock,
      side: "sell" as const,
      ratio: 100,
      clearingFirm: "CF1",
      shortSale: { type: "otherBroker" as const, mpid: "ABCD" },
    },
  ]
  fix.orders.placeCombo(combo, legs, Order.limit("buy", 1, 0.5).nonGuaranteed())
  const ab = await next()
  expect(all(ab, 624)).toEqual(["1", "5"])
  expect([all(ab, 6215), all(ab, 6216), get(ab, 6086)]).toEqual([["", "N"], ["", "ABCD"], "2"])
  expect([all(ab, 6680), get(ab, 6396), get(ab, 6401), get(ab, 6248)]).toEqual([
    ["", "CF1"],
    "O",
    "2",
    "1",
  ])

  const exempt = {
    contract: stock,
    side: "sell" as const,
    ratio: 100,
    shortSale: { type: "exempt" as const, reason: "vwap" as const },
  }
  fix.orders.placeCombo(combo, [legs[0]!, exempt], Order.limit("buy", 1, 0.5))
  const ab2 = await next()
  expect([all(ab2, 624), get(ab2, 1689)]).toEqual([["1", "6"], "9"])
})

test("busted and corrected fills are updates", async () => {
  const trade = fix.orders.place(AAPL, Order.limit("buy", 100, 150))
  const id = get(await next(), 11)
  ib.send("8", fill(id, "E1", 40, 150, 40, 150))
  ib.send("8", fill(id, "E2", 10, 150, 50, 150))
  ib.send("8", [...set(set(fill(id, "E3", 40, 151, 40, 151), 20, 2), 17, "E3"), [19, "E1"]])
  ib.send("8", [...set(fill(id, "E4", 0, 0, 40, 151), 20, 1), [19, "E2"]])
  const seen: string[] = []
  for await (const u of trade.updates()) {
    seen.push(
      u.type === "status"
        ? u.status
        : u.type === "fill"
          ? `fill ${u.fill.execId}`
          : `${u.type} ${u.execId}`,
    )
    if (seen.length === 5) break
  }
  expect(seen).toEqual(["fill E1", "submitted", "fill E2", "corrected E1", "busted E2"])
  expect(trade.fills.map((f) => [f.execId, f.price])).toEqual([["E3", 151]])
})

test("connect sends the CompIDs and the sender location, and refuses a bad CA file", async () => {
  fix.close()
  await ib.dropConnection()
  const options = {
    port: ib.port,
    senderCompId: "CLIENT",
    account: "U1",
    senderSubId: "S1",
    onBehalfOf: { compId: "OB", subId: "OS" },
  }
  const path = `${tmpdir()}/ibkit-node-fix-${process.pid}.seq`
  await using located = await connect({
    ...options,
    senderLocationId: "US,NY",
    store: path,
    heartbeat: 10,
  })
  located.orders.place(AAPL, Order.limit("buy", 1, 1))
  expect(get(await next(), 142)).toBe("US,NY")
  expect(existsSync(path)).toBe(true)
  located.close()
  rmSync(path, { force: true })
  rmSync(`${path}.msgs`, { force: true })
  const tls = connect({ ...options, tls: { caFile: "/nonexistent/ca.pem" } })
  await expect(tls).rejects.toBeInstanceOf(InvalidArgumentError)
  await expect(tls).rejects.toThrow("tls.caFile")
})
