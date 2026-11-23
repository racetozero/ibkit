// End-to-end tests of the advisor, scanner, news, WSH and display group
// namespaces against the fake TWS server, with the scenarios of
// crates/ibkit/tests/client_services.rs.
import { expect, test } from "bun:test"
import {
  Contract,
  type DisplayGroupContract,
  InvalidArgumentError,
  type ScannerSubscription,
  WshFilter,
} from "../ts/index.js"
import { first, m, until, useTws } from "./fake_tws.js"

const t = useTws()

const TOP_GAINERS: ScannerSubscription = {
  instrument: "STK",
  location: "STK.US.MAJOR",
  scanCode: "TOP_PERC_GAIN",
  rows: 10,
  priceAbove: 5,
}

test("advisor reads and replaces the XML", async () => {
  expect(await t.ib.advisor.read("aliases")).toBe("<ListOfGroups/>")
  expect(t.requests("18")[0]?.[2]).toBe("3")
  expect(await t.ib.advisor.replace("groups", "<ListOfGroups/>")).toBe("Groups replaced")
  expect(t.requests("19")[0]?.slice(2, 4)).toEqual(["1", "<ListOfGroups/>"])
  await expect(t.ib.advisor.replace("groups", "BAD")).rejects.toMatchObject({ code: 10229 })
  // TWS dropped FA profiles at server version 177.
  await expect(t.ib.advisor.read("profiles")).rejects.toBeInstanceOf(InvalidArgumentError)
})

test("scanner parameters return the XML", async () => {
  expect(await t.ib.scanner.parameters()).toBe("<ScanParameterResponse/>")
})

test("scan returns one result set and cancels", async () => {
  const rows = await t.ib.scanner.scan(TOP_GAINERS)
  expect(rows.length).toBe(1)
  expect(rows[0]).toMatchObject({ rank: 0, distance: null, legs: null })
  expect([
    rows[0]?.contractDetails.contract.symbol,
    rows[0]?.contractDetails.contract.conId,
  ]).toEqual(["AAPL", 265598])
  const req = t.requests("22")[0] ?? []
  expect(req.slice(2, 7)).toEqual(["10", "STK", "STK.US.MAJOR", "TOP_PERC_GAIN", "5"])
  await until(() => t.requests("23").length === 1)
  expect(t.requests("23")[0]?.[2]).toBe(req[1] as string)
})

test("a scan fails with the TWS error, and so does a scan stream", async () => {
  const bad = { ...TOP_GAINERS, scanCode: "BAD" }
  await expect(t.ib.scanner.scan(bad)).rejects.toMatchObject({ code: 162 })
  await expect(first(t.ib.scanner.stream(bad))).rejects.toMatchObject({ code: 162 })
})

test("a scan stream yields each result set and close cancels it", async () => {
  const stream = t.ib.scanner.stream(TOP_GAINERS)
  expect((await first(stream))[0]?.contractDetails.contract.symbol).toBe("AAPL")
  const reqId = t.requests("22")[0]?.[1] as string
  // prettier-ignore
  t.tws.send(m(20, 3, reqId, 1, 0, 272093, 'MSFT', 'STK', '', 0, '', 'SMART', 'USD', 'MSFT', 'NMS', 'NMS', '1.5', '', '', ''))
  const second = await first(stream)
  expect([second[0]?.contractDetails.contract.symbol, second[0]?.distance]).toEqual(["MSFT", "1.5"])
  stream.close()
  await until(() => t.requests("23").length === 1)
  expect(t.requests("23")[0]?.[2]).toBe(reqId)
})

test("news lists the providers and reads text and binary articles", async () => {
  expect(await t.ib.news.providers()).toEqual([
    { code: "BRFG", name: "Briefing.com General Market Columns" },
    { code: "BZ", name: "Benzinga Pro" },
  ])
  expect(await t.ib.news.article("BRFG", "BRFG$1")).toEqual({
    type: "text",
    text: "<p>Apple beats</p>",
  })
  expect(await t.ib.news.article("BRFG", "PDF")).toEqual({ type: "binary", base64: "JVBERi0xLjQ=" })
  await expect(t.ib.news.article("BRFG", "MISSING")).rejects.toMatchObject({ code: 10172 })
})

test("news headlines are typed and the range is sent in the TWS format", async () => {
  const headlines = await t.ib.news.headlines(265598, ["BRFG", "BZ"], {
    start: new Date("2026-01-01T00:00:00Z"),
  })
  expect(headlines[0]).toEqual({
    time: new Date("2026-01-02T15:04:05Z"),
    provider: "BRFG",
    articleId: "BRFG$1",
    headline: "Apple beats",
    extraData: null,
  })
  expect(headlines.length).toBe(2)
  expect(t.requests("86")[0]?.slice(2, 7)).toEqual([
    "265598",
    "BRFG+BZ",
    "2026-01-01 00:00:00.0",
    "",
    "10",
  ])
  await expect(t.ib.news.headlines(1, ["BRFG"])).rejects.toMatchObject({ code: 10276 })
})

test("bulletins stream typed bulletins, one stream at a time, and close cancels", async () => {
  const bulletins = t.ib.news.bulletins(true)
  expect(await first(bulletins)).toEqual({
    id: 7,
    kind: "exchangeUnavailable",
    message: "Trading on NYSE is halted",
    exchange: "NYSE",
  })
  expect((await first(bulletins)).kind).toBe("exchangeAvailable")
  expect(t.requests("12")[0]?.[2]).toBe("1")
  expect(() => t.ib.news.bulletins()).toThrow("already open")
  bulletins.close()
  await until(() => t.requests("13").length === 1)
  t.ib.news.bulletins().close()
})

test("a bulletin stream ends with a ConnectionError when the connection closes", async () => {
  const bulletins = t.ib.news.bulletins()
  const loop = (async () => {
    for await (const _ of bulletins) {
    }
  })()
  await t.ib.close()
  await expect(loop).rejects.toMatchObject({ name: "ConnectionError" })
})

test("wsh meta returns the JSON and cancels", async () => {
  expect(await t.ib.wsh.meta()).toEqual({ event_types: [] })
  await until(() => t.requests("101").length === 1)
})

test("wsh events send the filter and return one value per event", async () => {
  const filter = WshFilter.filter(
    { watchlist: ["8314"] },
    { fillWatchlist: true, start: "2026-01-02", limit: 5 },
  )
  const events = await t.ib.wsh.events(filter)
  expect(events).toEqual([{ event_type: "wshe_ed" }, { event_type: "wshe_div" }])
  expect(t.requests("102")[0]?.slice(2, 10)).toEqual([
    "2147483647",
    '{"watchlist":["8314"]}',
    "1",
    "0",
    "0",
    "20260102",
    "",
    "5",
  ])
  await expect(t.ib.wsh.events(WshFilter.contract(1))).rejects.toMatchObject({ code: 10276 })
})

test("display groups list the group ids", async () => {
  expect(await t.ib.displayGroups.list()).toEqual([4, 1, 2])
})

test("a display group stream follows and sets the contract, also while a loop waits", async () => {
  const group = t.ib.displayGroups.subscribe(4)
  const seen: DisplayGroupContract[] = []
  let resolve!: () => void
  const enough = new Promise<void>((r) => {
    resolve = r
  })
  const loop = (async () => {
    for await (const contract of group) {
      seen.push(contract)
      if (seen.length === 4) resolve()
    }
  })()
  await until(() => seen.length === 1)
  expect(seen[0]).toEqual({ type: "contract", conId: 8314, exchange: "SMART" })
  const reqId = t.requests("68")[0]?.[2] as string
  // The user picks a combo in TWS, then clears the group.
  t.tws.send(m(68, 1, reqId, "combo"))
  t.tws.send(m(68, 1, reqId, "none"))
  await until(() => seen.length === 3)
  // The loop waits for the next contract while update sets one.
  group.update({ type: "contract", conId: 8314, exchange: "ARCA" })
  await enough
  expect(seen.slice(1)).toEqual([
    { type: "combo" },
    { type: "empty" },
    { type: "contract", conId: 8314, exchange: "ARCA" },
  ])
  expect(t.requests("69")[0]?.slice(2, 4)).toEqual([reqId, "8314@ARCA"])
  expect(() => group.update({ type: "combo" })).toThrow(InvalidArgumentError)
  group.close()
  await loop
  await until(() => t.requests("70").length === 1)
  expect(t.requests("70")[0]?.[2]).toBe(reqId)
})

test("a refused display group stream ends with the error", async () => {
  await expect(first(t.ib.displayGroups.subscribe(9))).rejects.toMatchObject({ code: 10175 })
})

test("news ticks stream the live headlines of a provider", async () => {
  await using news = t.ib.news.ticks(Contract.stock("NEWSX"), { provider: "BRFG" })
  expect(await first(news)).toEqual({
    time: new Date(1767225600000),
    provider: "BRFG",
    articleId: "BRFG$9",
    headline: "Apple news",
    extraData: "K:1.0",
  })
  // REQ_MKT_DATA: the generic ticks (field 16) without the default ticks.
  expect(t.requests("1")[0]?.[16]).toBe("mdoff,292:BRFG")
})

test("article and headlines send their options", async () => {
  await t.ib.news.article("BRFG", "BRFG$1", { options: [{ tag: "k", value: "v" }] })
  expect(t.requests("84")[0]?.slice(2)).toEqual(["BRFG", "BRFG$1", "k=v;"])
})

test("a scan sends the filters of the subscription", async () => {
  const subscription: ScannerSubscription = {
    instrument: "BOND",
    location: "BOND.US",
    scanCode: "HIGH_COUPON",
    couponRateAbove: 4,
    spRatingAbove: "A",
    excludeConvertible: true,
    stockTypeFilter: "CORP",
  }
  await t.ib.scanner.scan(subscription)
  const sent = t.requests("22")[0] ?? []
  for (const value of ["BOND", "BOND.US", "HIGH_COUPON", "4", "A", "1", "CORP"])
    expect(sent).toContain(value)
})
