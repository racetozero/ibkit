// The TWS models against the Rust types: every field of the Rust dump
// (`cargo run -p ibkit --example dump_defaults`) is in the model and the
// model has no other field; the converter maps the friendly names and IB's
// placeholders both ways.
import { expect, test } from "bun:test"
import { resolve } from "node:path"
import { Contract, InvalidArgumentError, Order } from "../ts/index.js"
import { TWS_SCHEMA } from "../ts/tws_models.js"
import { fromTws, toTws } from "../ts/tws_wire.js"

const ROOT = resolve(import.meta.dir, "../../..")
const dumped = Bun.spawnSync(["cargo", "run", "-q", "-p", "ibkit", "--example", "dump_defaults"], {
  cwd: ROOT,
})
const DUMP = JSON.parse(dumped.stdout.toString()) as Record<string, Record<string, unknown>>

/** The model fields whose name is not the wire (serde) name: the friendly
 * names, then the Rust fields that serde renames. */
const RENAMED: Record<string, Record<string, string>> = {
  Order: {
    side: "action",
    quantity: "totalQuantity",
    limitPrice: "lmtPrice",
    stopPrice: "auxPrice",
  },
  Execution: { account: "acctNumber" },
  SoftDollarTier: { value: "val" },
  CommissionReport: { realizedPnl: "realizedPNL", yield: "yield_" },
  FamilyCode: { accountId: "accountID", familyCode: "familyCodeStr" },
}

for (const [type, rows] of Object.entries(TWS_SCHEMA)) {
  test(`${type} has every field of the Rust type and no other`, () => {
    // TagValue is not in the dump: its fields are `tag` and `value`.
    const wire = Object.keys(DUMP[type] ?? { tag: "", value: "" }).sort()
    expect(rows.map(([, name]) => name).sort()).toEqual(wire)
    for (const [key, name] of rows) expect([key, RENAMED[type]?.[key] ?? key]).toEqual([key, name])
  })
}

test("the converter maps the friendly names and the placeholders both ways", () => {
  const wire = DUMP.Order!
  const order = fromTws<Order>("Order", wire)
  expect([
    order.limitPrice,
    order.stopPrice,
    order.minQty,
    order.openClose,
    order.transmit,
  ]).toEqual([null, null, null, "O", true])
  expect(order.softDollarTier).toEqual({ name: null, value: null, displayName: null })
  expect(toTws("Order", order)).toEqual(wire)
  const limit = toTws("Order", Order.limit("sell", 5, 99.5)) as Record<string, unknown>
  expect([limit.action, limit.totalQuantity, limit.lmtPrice, limit.auxPrice]).toEqual([
    "SELL",
    5,
    99.5,
    1.7976931348623157e308,
  ])
  expect(() => toTws("Order", { ...Order.market("buy", 1), lmtPrice: 1 }, "The order")).toThrow(
    'The order has no field "lmtPrice". Use the fields of Order: orderId, clientId, permId, side, quantity,',
  )
  expect(() => toTws("Order", { side: "long" }, "The order")).toThrow(InvalidArgumentError)
})

test("an order sets any field with a spread, and the IB features build on it", () => {
  const order = {
    ...Order.limit("buy", 100, 150),
    tif: "GTC",
    outsideRth: true,
    trailingPercent: 2,
  }
  expect([order.tif, order.outsideRth, order.trailingPercent, order.side]).toEqual([
    "GTC",
    true,
    2,
    "buy",
  ])
  const algo = Order.withAlgo(order, { type: "adaptive", priority: "patient" })
  expect([algo.algoStrategy, algo.algoParams, algo.tif]).toEqual([
    "Adaptive",
    [{ tag: "adaptivePriority", value: "Patient" }],
    "GTC",
  ])
  const oca = Order.withOca(algo, "g1", "cancelWithBlock")
  expect([oca.ocaGroup, oca.ocaType, oca.algoStrategy]).toEqual(["g1", 1, "Adaptive"])
  const conditions = Order.withConditions(
    order,
    [
      {
        type: "percentChange",
        conjunction: "a",
        isMore: true,
        changePercent: 5,
        conId: 265598,
        exch: "SMART",
      },
    ],
    "cancel",
    true,
  )
  expect([
    conditions.conditions[0]?.type,
    conditions.conditionsCancelOrder,
    conditions.conditionsIgnoreRth,
  ]).toEqual(["percentChange", true, true])
  // TWS's condType crosses in the wire form only.
  expect(
    (toTws("Order", conditions) as { conditions: { condType: string }[] }).conditions[0]?.condType,
  ).toBe("7")
  expect(() => toTws("OrderCondition", { type: "news" }, "The condition")).toThrow(
    "The condition has the type \"news\"; use 'price', 'time',",
  )
  const short = toTws("Order", Order.market("sellShort", 100)) as { action: string }
  expect([short.action, fromTws<Order>("Order", short).side]).toEqual(["SSHORT", "sellShort"])
  const stop = Order.withAdjustableStop(Order.stop("sell", 100, 140), {
    trigger: 150,
    adjusted: { type: "stop", stop: 145 },
  })
  expect([stop.triggerPrice, stop.adjustedOrderType, stop.adjustedStopPrice]).toEqual([
    150,
    "STP",
    145,
  ])
})

test("no two wire types have the same fields, so fromWire finds each one", () => {
  const signatures = Object.values(TWS_SCHEMA).map((rows) =>
    rows
      .map(([, name]) => name)
      .sort()
      .join(","),
  )
  expect(new Set(signatures).size).toBe(signatures.length)
})

test("an answer has the models: a resolved contract has null for its empty texts and goes back as it is", async () => {
  const { start } = await import("./fake_tws.js")
  const { tws, ib } = await start()
  const aapl = await ib.contracts.resolve(Contract.stock("AAPL"))
  expect([aapl.conId, aapl.right, aapl.lastTradeDateOrContractMonth, aapl.primaryExchange]).toEqual(
    [265598, null, null, "NASDAQ"],
  )
  const [details] = await ib.contracts.details(aapl)
  expect([details?.contract.symbol, details?.longName, details?.evRule]).toEqual([
    "AAPL",
    "APPLE INC",
    null,
  ])
  expect(await ib.orders.place(aapl, Order.limit("buy", 100, 150)).done()).toBe("filled")
  await ib.close()
  tws.close()
})
