// End-to-end tests of the client API's connection, contracts and orders
// against the in-process fake TWS server, with the scenarios of
// crates/ibkit/tests/client.rs and client_account.rs.
import { expect, test } from "bun:test"
import {
  AmbiguousContractError,
  type Client,
  ConnectionError,
  Contract,
  ContractNotFoundError,
  connect,
  InvalidArgumentError,
  native,
  Order,
  OrderRejectedError,
  RequestError,
  TwsOrderRejectedError,
  type VerifyChallenge,
} from "../ts/index.js"
import { ACCOUNT, FILLED_ORDER, first, m, RULES, start, until, useTws } from "./fake_tws.js"

const t = useTws()

/** A fake TWS at `serverVersion` and a client with `options`. */
async function connectTo(serverVersion: number, options: Parameters<typeof connect>[0] = {}) {
  const tws = await native.fakeTws({
    serverVersion,
    nextValidId: 1000,
    accounts: ACCOUNT,
    rules: RULES,
  })
  return { tws, ib: await connect({ port: tws.port, requestTimeout: 5, ...options }) }
}

const sign = (c: VerifyChallenge) => ({
  apiData: `signed:${c.apiData}`,
  xyzResponse: c.xyzChallenge === null ? null : `${c.xyzChallenge}-answer`,
})

// ---- connection -------------------------------------------------------------

test("connect loads the accounts and close disconnects", async () => {
  expect(t.ib.isConnected).toBe(true)
  expect(t.ib.accounts).toEqual([ACCOUNT])
  expect(t.ib.serverVersion).toBe(178)
  let disposed: Client | undefined
  {
    await using second = await connect({ port: t.tws.port, clientId: 2, requestTimeout: 5 })
    expect(second.isConnected).toBe(true)
    disposed = second
  }
  expect(disposed.isConnected).toBe(false)
})

test("connect sends the connect options and the optional capabilities", async () => {
  await using _ib = await connect({
    port: t.tws.port,
    clientId: 2,
    connectOptions: "+PACEAPI",
    optionalCapabilities: "cap1",
  })
  expect(t.tws.handshake()).toEndWith(" +PACEAPI")
  // The first START_API is the one of the test's own client.
  expect(await t.tws.nextRequestWithId(71)).toEqual(["71", "2", "1", ""])
  expect(await t.tws.nextRequestWithId(71)).toEqual(["71", "2", "2", "cap1"])
})

test("verify signs the challenge right after the API starts", async () => {
  await using ib = await connect({
    port: t.tws.port,
    clientId: 2,
    verify: { apiName: "ibkit-test", apiVersion: "1.0", sign },
  })
  expect(ib.isConnected).toBe(true)
  expect(t.requests("65")).toEqual([["65", "1", "ibkit-test", "1.0"]])
  expect(t.requests("66")).toEqual([["66", "1", "signed:challenge:ibkit-test"]])
})

test("verify with an ISV key answers the xyz challenge", async () => {
  const verify = { apiName: "app", apiVersion: "1.0", opaqueIsvKey: "isv-key", sign }
  await using _ib = await connect({ port: t.tws.port, clientId: 2, verify })
  expect(t.requests("72")).toEqual([["72", "1", "app", "1.0", "isv-key"]])
  expect(t.requests("73")).toEqual([["73", "1", "signed:challenge:isv-key", "xyz-answer"]])
})

test("a refused verification fails connect", async () => {
  const refused = connect({
    port: t.tws.port,
    clientId: 2,
    verify: { apiName: "other-app", apiVersion: "1.0", sign },
  })
  await expect(refused).rejects.toThrow("the signature is not valid")
  const verify = {
    apiName: "ibkit-test",
    apiVersion: "1.0",
    sign: () => {
      throw new Error("no key")
    },
  }
  const failed = connect({ port: t.tws.port, clientId: 3, verify })
  await expect(failed).rejects.toBeInstanceOf(ConnectionError)
  await expect(failed).rejects.toThrow("no key")
})

test("server time is in seconds before version 197 and in milliseconds from it", async () => {
  expect(await t.ib.serverTime()).toEqual(new Date(1767225600 * 1000))
  const { tws, ib } = await connectTo(200)
  expect(await ib.serverTime()).toEqual(new Date(1767225600123))
  await ib.close()
  tws.close()
})

test("setLogLevel sends the TWS level", async () => {
  t.ib.setLogLevel("detail")
  await until(() => t.requests("14").length === 1)
  expect(t.requests("14")[0]).toEqual(["14", "1", "5"])
})

test("userInfo has the white branding id", async () => {
  expect(await t.ib.userInfo()).toEqual({ whiteBrandingId: "brand-1" })
})

test("config reads and updates the typed settings", async () => {
  const tws = await native.fakeTws({
    serverVersion: 226,
    nextValidId: 1000,
    accounts: ACCOUNT,
    protobufConfig: true,
  })
  await using ib = await connect({ port: tws.port, requestTimeout: 5 })
  const config = await ib.config()
  const settings = config.api?.settings
  expect([settings?.readOnlyApi, settings?.socketPort, settings?.masterClientId]).toEqual([
    true,
    7497,
    null,
  ])
  expect(settings?.trustedIps).toEqual(["10.0.0.1"])
  expect(config.messages[0]?.id).toBe(7)
  const result = await ib.updateConfig({ api: { settings: { readOnlyApi: false } } })
  expect(result.status).toBe("SUCCESS")
  expect(result.changedFields).toEqual(["readOnlyApi"])
  expect(result.warnings[0]?.messageId).toBe(3)
  tws.close()
})

test("config needs server version 219", async () => {
  await expect(t.ib.config()).rejects.toThrow("219")
})

// ---- contracts --------------------------------------------------------------

test("resolve returns the one matching contract", async () => {
  const aapl = await t.ib.contracts.stock("AAPL")
  expect([aapl.conId, aapl.exchange, aapl.primaryExchange]).toEqual([265598, "SMART", "NASDAQ"])
  const asked = t.requests("9").length
  // A resolved contract needs no second request.
  expect(await t.ib.contracts.resolve(aapl)).toEqual(aapl)
  expect(t.requests("9").length).toBe(asked)
})

test("resolve says why it cannot pick one contract", async () => {
  const notFound = t.ib.contracts.resolve(Contract.stock("XYZ"))
  await expect(notFound).rejects.toBeInstanceOf(ContractNotFoundError)
  await expect(notFound).rejects.toMatchObject({ contract: "STK XYZ SMART USD", code: 200 })

  const error = await t.ib.contracts.resolve(Contract.stock("AMB")).catch((e: unknown) => e)
  expect(error).toBeInstanceOf(AmbiguousContractError)
  expect((error as AmbiguousContractError).candidates.map((c) => c.conId)).toEqual([265598, 265599])
})

test("details and search", async () => {
  const [details] = await t.ib.contracts.details(Contract.stock("AAPL"))
  expect([details?.contract.conId, details?.longName]).toEqual([265598, "APPLE INC"])
  const [found, ...rest] = await t.ib.contracts.search("AAP")
  expect(rest).toEqual([])
  expect([
    found?.contract.conId,
    found?.contract.primaryExchange,
    found?.contract.description,
    found?.derivativeSecTypes,
  ]).toEqual([265598, "NASDAQ", "APPLE INC", ["OPT", "WAR"]])
  expect(t.requests("81")[0]?.[2]).toBe("AAP")
})

test("option chains resolve the underlying and sort", async () => {
  const chains = await t.ib.contracts.optionChains(Contract.stock("AAPL"))
  expect(t.requests("78")[0]?.slice(2, 6)).toEqual(["AAPL", "", "STK", "265598"])
  expect(chains).toEqual([
    {
      exchange: "SMART",
      underlyingConId: 265598,
      tradingClass: "AAPL",
      multiplier: 100,
      expirations: ["2026-01-16", "2026-02-20"],
      strikes: [150, 175, 200],
    },
  ])
})

test("option chains of a future name the exchange of its options", async () => {
  await t.ib.contracts.optionChains(
    { ...Contract.future("ES", "202603", "CME"), conId: 495512563 },
    { exchange: "CME" },
  )
  expect(t.requests("78")[0]?.slice(2, 6)).toEqual(["ES", "CME", "FUT", "495512563"])
})

test("market rule and smart components", async () => {
  expect(await t.ib.contracts.marketRule(26)).toEqual([
    { lowEdge: 0, increment: 0.0001 },
    { lowEdge: 1, increment: 0.01 },
  ])
  const components = await t.ib.contracts.smartComponents("a6")
  expect(components.map((c) => c.exchange)).toEqual(["NYSE", "ARCA"])
})

// ---- orders -----------------------------------------------------------------

test("a filled order is done with its fill", async () => {
  const trade = t.ib.orders.place(Contract.stock("AAPL"), Order.limit("buy", 100, 150))
  expect(await trade.done({ signal: AbortSignal.timeout(5000) })).toBe("filled")
  expect([trade.filled, trade.remaining, trade.avgFillPrice]).toEqual([100, 0, 150])
  expect(trade.order).toMatchObject({
    side: "buy",
    quantity: 100,
    orderType: "LMT",
    limitPrice: 150,
    stopPrice: null,
  })
  const [fill] = trade.fills
  expect(fill?.execution).toMatchObject({
    side: "buy",
    shares: 100,
    price: 150,
    orderId: trade.orderId,
  })
  expect([
    fill?.commissionReport?.commission,
    fill?.commissionReport?.currency,
    fill?.realizedPnl,
  ]).toEqual([1, "USD", null])
  expect(fill?.time).toBeInstanceOf(Date)
})

test("updates replay the history since placement, then follow the order", async () => {
  const trade = t.ib.orders.place(Contract.stock("MSFT"), Order.limit("buy", 100, 150))
  await until(() => trade.status === "submitted")
  const updates = trade.updates()
  // The fill sequence of FILLED_ORDER, sent for this order.
  const id = String(trade.orderId)
  for (const message of FILLED_ORDER.slice(2))
    t.tws.send(message.map((f) => (f === "{1}" ? id : f)))
  const seen: string[] = []
  for await (const u of updates)
    seen.push(u.type === "status" ? u.status : `fill ${u.fill.execution.shares}`)
  expect(seen).toEqual(["pendingSubmit", "submitted", "fill 100", "filled"])
  expect(await trade.done()).toBe("filled")
  // Taken after the order is done, the updates replay its history and end.
  const replay: string[] = []
  for await (const u of trade.updates()) replay.push(u.type)
  expect(replay).toEqual(["status", "status", "fill", "status"])
})

test("a rejected order fails with the reason", async () => {
  const trade = t.ib.orders.place(Contract.stock("REJ"), Order.limit("buy", 1, 1))
  const error = await trade.done().catch((e: unknown) => e)
  expect(error).toBeInstanceOf(TwsOrderRejectedError)
  // The base class of the TWS and FIX rejections.
  expect(error).toBeInstanceOf(OrderRejectedError)
  expect(error).toMatchObject({ orderId: trade.orderId, code: 201 })
  expect((error as OrderRejectedError).reason).toContain("no trading permissions")
})

test("a cancelled order is done as cancelled", async () => {
  const trade = t.ib.orders.place(Contract.stock("MSFT"), Order.limit("buy", 100, 150))
  expect(t.ib.orders.open().length).toBe(1)
  trade.cancel()
  expect(await trade.done()).toBe("cancelled")
  expect(t.ib.orders.open()).toEqual([])
})

test("done rejects with the signal reason and the order keeps working", async () => {
  const trade = t.ib.orders.place(Contract.stock("MSFT"), Order.limit("buy", 100, 150))
  await until(() => trade.status === "submitted")
  const abort = new AbortController()
  const done = trade.done({ signal: abort.signal })
  abort.abort(new Error("stop waiting"))
  await expect(done).rejects.toThrow("stop waiting")
  expect(trade.status).toBe("submitted")
})

test("done fails with ConnectionError when the connection closes first", async () => {
  const trade = t.ib.orders.place(Contract.stock("MSFT"), Order.limit("buy", 100, 150))
  await until(() => trade.status === "submitted")
  const done = trade.done()
  await t.ib.close()
  await expect(done).rejects.toBeInstanceOf(ConnectionError)
})

test("modify sends the changed order under the same id", async () => {
  const trade = t.ib.orders.place(Contract.stock("MOD"), Order.limit("buy", 100, 150))
  await until(() => t.requests("3").length === 1)
  trade.modify({ limitPrice: 149.5 })
  trade.modify({ quantity: 50 })
  await until(() => t.requests("3").length === 3)
  const [first, , third] = t.requests("3")
  expect(third?.[1]).toBe(first?.[1] as string)
  // The second change builds on the first.
  expect(third ?? []).toContain("149.5")
  expect(trade.order).toMatchObject({ limitPrice: 149.5, quantity: 50 })
  // Any field of Order changes; another name fails before anything is sent.
  trade.modify({ tif: "GTC", outsideRth: true, trailingPercent: null })
  await until(() => t.requests("3").length === 4)
  expect(trade.order).toMatchObject({ tif: "GTC", outsideRth: true, quantity: 50 })
  expect(() => trade.modify({ lmtPrice: 1 } as never)).toThrow(
    'trade.modify got "lmtPrice", which is not a field of Order. Use the fields of Order: orderId,',
  )
  expect(t.requests("3").length).toBe(4)
})

test("an order sends every field: an algo and the IB placeholders for null", async () => {
  const order = Order.withAlgo(
    { ...Order.limit("buy", 100, 150), tif: "GTC", minQty: 10, percentOffset: null },
    { type: "adaptive", priority: "urgent" },
  )
  t.ib.orders.place(Contract.stock("MOD"), order)
  await until(() => t.requests("3").length === 1)
  const sent = t.requests("3")[0] ?? []
  expect(sent).toContain("Adaptive")
  expect(sent).toContain("adaptivePriority")
  expect(sent).toContain("Urgent")
  expect(sent).toContain("GTC")
  expect(sent).toContain("10")
})

test("a trade has the status fields of TWS and cancels with the manual cancel fields", async () => {
  const trade = t.ib.orders.place(Contract.stock("AAPL"), Order.limit("buy", 100, 150))
  expect(await trade.done()).toBe("filled")
  expect([trade.lastFillPrice, trade.whyHeld, trade.advancedReject]).toEqual([150, null, null])
  // FILLED_ORDER's openOrder has the commission 1.5 in USD.
  expect(trade.orderState).toMatchObject({
    status: "Submitted",
    commission: 1.5,
    commissionCurrency: "USD",
    minCommission: null,
  })
  expect(trade.order).toMatchObject({ side: "buy", openClose: "O", minQty: null, account: null })
  const other = t.ib.orders.place(Contract.stock("MSFT"), Order.limit("buy", 100, 150))
  await until(() => other.status === "submitted")
  other.cancelWith({ manual: true, extOperator: "desk1" })
  await until(() => t.requests("4").length === 1)
  t.ib.orders.cancelAllWith({ manual: false })
  await until(() => t.requests("58").length === 1)
})

test("bound yields the order ids that TWS binds", async () => {
  await using bound = t.ib.orders.bound()
  t.tws.send(m(100, 123456, 0, 77))
  expect(await first(bound)).toEqual({ permId: 123456, clientId: 0, orderId: 77 })
})

test("cancelAll sends the global cancel", async () => {
  t.ib.orders.cancelAll()
  await until(() => t.requests("58").length === 1)
})

test("allOpen returns the orders of every client, which this client cannot change", async () => {
  const trades = await t.ib.orders.allOpen()
  expect(trades.map((trade) => [trade.orderId, trade.contract.symbol])).toEqual([[2001, "OTHER"]])
  expect(() => trades[0]?.cancel()).toThrow("Connect with client id 7")
  expect(t.ib.orders.open()).toEqual([])
})

test("bindManualOrders needs client id 0", async () => {
  expect(() => t.ib.orders.bindManualOrders(true)).toThrow(InvalidArgumentError)
  await using zero = await connect({ port: t.tws.port, clientId: 0, requestTimeout: 5 })
  zero.orders.bindManualOrders(false)
  // Client id 0 binds at connect, then the call unbinds.
  await until(() => t.requests("15").length === 2)
  expect(t.requests("15")).toEqual([
    ["15", "1", "1"],
    ["15", "1", "0"],
  ])
})

test("completed returns the order with its status and time", async () => {
  const [order, ...rest] = await t.ib.orders.completed(true)
  expect(rest).toEqual([])
  expect([order?.contract.symbol, order?.status, order?.completedStatus]).toEqual([
    "AAPL",
    "filled",
    "Filled Size: 100",
  ])
  expect(order?.order).toMatchObject({
    side: "buy",
    quantity: 100,
    limitPrice: 150.5,
    orderRef: "ref",
  })
  expect(order?.completedTime).toEqual(new Date("2026-01-02T15:00:00Z"))
})

test("executions have commissions, and realized P&L only when set", async () => {
  const since = new Date("2026-01-02T14:30:00Z")
  const fills = await t.ib.orders.executions({ symbol: "EXEC", side: "buy", since })
  const request = t.requests("7").find((r) => r[6] === "EXEC")
  expect(request?.slice(5, 10)).toEqual(["20260102-14:30:00", "EXEC", "", "", "BUY"])
  expect(
    fills.map((f) => [f.execution.execId, f.commissionReport?.commission, f.realizedPnl]),
  ).toEqual([
    ["x1", 1, null],
    ["x2", 1, 12.5],
  ])
})

test("exercise sends the action and override", async () => {
  const option = { ...Contract.stock(""), conId: 555 }
  t.ib.orders.exercise(option, "lapse", 2, { account: ACCOUNT, overrideRules: true })
  await until(() => t.requests("21").length === 1)
  expect(t.requests("21")[0]?.slice(-4)).toEqual(["2", "2", ACCOUNT, "1"])
  expect(() => t.ib.orders.exercise(option, "exercise", 0)).toThrow("1 or more")
})

test("soft dollar tiers are listed", async () => {
  expect(await t.ib.orders.softDollarTiers()).toEqual([
    { name: "TierA", value: "1", displayName: "Tier A" },
  ])
})

test("preview gives the margin without placing the order", async () => {
  const p = await t.ib.orders.preview(Contract.stock("WHATIF"), Order.limit("buy", 100, 150))
  expect(p.initMargin).toEqual({ before: null, change: 2500.5, after: null })
  expect([p.commission, p.minCommission, p.commissionCurrency, p.warning]).toEqual([
    1.5,
    null,
    "USD",
    null,
  ])
  expect(t.ib.orders.open()).toEqual([])
  const refused = t.ib.orders.preview(Contract.stock("NOMARGIN"), Order.market("buy", 1))
  await expect(refused).rejects.toBeInstanceOf(RequestError)
  await expect(refused).rejects.toMatchObject({ code: 201 })
})

test("a request that gets no answer fails with a TimeoutError", async () => {
  const { tws, ib } = await start(178, { requestTimeout: 0.2 })
  await expect(ib.history.earliest(Contract.stock("SLOW"))).rejects.toMatchObject({
    name: "TimeoutError",
  })
  await ib.close()
  tws.close()
})
