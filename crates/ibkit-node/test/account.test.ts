// End-to-end tests of the account namespace against the fake TWS server,
// with the scenarios of crates/ibkit/tests/client_account.rs.
import { expect, test } from "bun:test"
import { RequestError } from "../ts/index.js"
import { ACCOUNT, first, PORTFOLIO_ACCOUNT, until, useTws } from "./fake_tws.js"

const t = useTws()

test("summary returns typed values and cancels", async () => {
  const values = await t.ib.account.summary(null, ["netLiquidation", "ledgerAll"])
  const request = t.requests("62")[0] ?? []
  expect(request.slice(3)).toEqual(["All", "NetLiquidation,$LEDGER:ALL"])
  await until(() => t.requests("63").length === 1)
  expect(t.requests("63")[0]?.[2]).toBe(request[2] as string)
  expect(values).toEqual([
    {
      account: ACCOUNT,
      tag: "NetLiquidation",
      value: "100000",
      amount: 100000,
      currency: "USD",
      modelCode: null,
    },
  ])
})

test("summary fails with the TWS error and asks for every standard tag", async () => {
  const summary = t.ib.account.summary("NoSuchGroup")
  await expect(summary).rejects.toBeInstanceOf(RequestError)
  await expect(summary).rejects.toMatchObject({ code: 321 })
  const tags = t.requests("62")[0]?.[4] ?? ""
  expect(tags).toStartWith("AccountType,NetLiquidation")
  expect(tags).toEndWith("Leverage")
})

test("values returns the values and the portfolio and unsubscribes", async () => {
  const snapshot = await t.ib.account.values(PORTFOLIO_ACCOUNT)
  await until(() => t.requests("6").length === 2)
  expect(t.requests("6")).toEqual([
    ["6", "2", "1", PORTFOLIO_ACCOUNT],
    ["6", "2", "0", PORTFOLIO_ACCOUNT],
  ])
  expect(snapshot.values.map((v) => [v.tag, v.amount, v.currency])).toEqual([
    ["NetLiquidation", 250000.5, "USD"],
    ["AccountType", null, null],
  ])
  expect(snapshot.portfolio[0]).toMatchObject({
    quantity: 10,
    marketPrice: 125.5,
    unrealizedPnl: 50,
    realizedPnl: null,
  })
  expect(snapshot.portfolio[0]?.contract.symbol).toBe("IBM")
})

test("values without an account uses the only one", async () => {
  const snapshot = await t.ib.account.values()
  expect(t.requests("6")[0]?.[3]).toBe(ACCOUNT)
  expect(snapshot.values[0]?.tag).toBe("NetLiquidation")
})

test("model values and model positions have their model and cancel", async () => {
  const values = await t.ib.account.modelValues(ACCOUNT, "")
  expect(values[0]).toMatchObject({ tag: "CashBalance", amount: 5000, modelCode: null })
  await until(() => t.requests("77").length === 1)
  const positions = await t.ib.account.modelPositions(ACCOUNT, "M1")
  expect(positions[0]).toMatchObject({ modelCode: "M1", quantity: 10, avgCost: 120.5 })
  await until(() => t.requests("75").length === 1)
})

test("positions are collected, then cancelled", async () => {
  const positions = await t.ib.account.positions()
  expect(positions).toEqual([
    {
      account: ACCOUNT,
      modelCode: null,
      contract: positions[0]!.contract,
      quantity: 10,
      avgCost: 120.5,
    },
  ])
  expect(positions[0]?.contract.symbol).toBe("IBM")
  await until(() => t.requests("64").length === 1)
})

test("pnl streams values with null for unset ones and close cancels it", async () => {
  const stream = t.ib.account.pnl("", "PARTIAL")
  const p = await first(stream)
  expect(p).toEqual({
    dailyPnl: 10.5,
    unrealizedPnl: null,
    realizedPnl: null,
    position: null,
    value: null,
  })
  expect(stream.latest).toEqual(p)
  const request = t.requests("92")[0] ?? []
  expect(request.slice(2)).toEqual([ACCOUNT, "PARTIAL"])
  stream.close()
  await until(() => t.requests("93").length === 1)
  expect(t.requests("93")[0]?.[1]).toBe(request[1] as string)
  // It can stream again.
  t.ib.account.pnl("", "PARTIAL").close()
})

test("a refused pnl stream ends with the error", async () => {
  const stream = t.ib.account.pnl(ACCOUNT, "REFUSED")
  await expect(first(stream)).rejects.toMatchObject({ code: 321 })
})

test("position pnl has the position and the value", async () => {
  await using stream = t.ib.account.positionPnl(8314)
  expect(await first(stream)).toEqual({
    dailyPnl: 1.5,
    unrealizedPnl: 2.5,
    realizedPnl: null,
    position: 10,
    value: 1255,
  })
})

test("family codes are listed", async () => {
  expect(await t.ib.account.familyCodes()).toEqual([{ accountId: ACCOUNT, familyCode: "F1" }])
})

test("summaryStream and modelValuesStream yield values until closed", async () => {
  {
    await using summary = t.ib.account.summaryStream(null, ["netLiquidation"])
    expect(await first(summary)).toMatchObject({
      account: ACCOUNT,
      tag: "NetLiquidation",
      amount: 100000,
    })
  }
  // Closing cancels the summary (CANCEL_ACCOUNT_SUMMARY).
  await until(() => t.requests("63").length === 1)
  {
    await using values = t.ib.account.modelValuesStream(ACCOUNT, "", { ledgerAndNlv: true })
    expect(await first(values)).toMatchObject({ tag: "CashBalance", amount: 5000 })
  }
  // REQ_ACCOUNT_UPDATES_MULTI with ledgerAndNlv (field 5), then the cancel.
  expect(t.requests("76")[0]?.[5]).toBe("1")
  await until(() => t.requests("77").length === 1)
})

test("updates yields the changes of an account and has the snapshot now", async () => {
  await using updates = t.ib.account.updates(PORTFOLIO_ACCOUNT)
  // TWS has one account update subscription per connection.
  expect(() => t.ib.account.updates(PORTFOLIO_ACCOUNT)).toThrow()
  const items = updates[Symbol.asyncIterator]()
  const seen: string[] = []
  while (!seen.includes("portfolio"))
    seen.push(((await items.next()).value as { type: string }).type)
  expect(seen).toEqual(["value", "value", "portfolio"])
  expect(updates.latest.values.map((v) => v.tag).sort()).toEqual(["AccountType", "NetLiquidation"])
  expect(updates.latest.portfolio[0]?.contract.symbol).toBe("IBM")
})

test("positionsStream and modelPositionsStream yield positions; one position stream per connection", async () => {
  {
    await using positions = t.ib.account.positionsStream()
    expect(await first(positions)).toMatchObject({ account: ACCOUNT, quantity: 10, avgCost: 120.5 })
    expect(positions.latest.map((p) => p.contract.symbol)).toEqual(["IBM"])
    expect(() => t.ib.account.positionsStream()).toThrow()
  }
  await using model = t.ib.account.modelPositionsStream(ACCOUNT, "M1")
  expect(await first(model)).toMatchObject({ modelCode: "M1", quantity: 10 })
})
