// The hand-written flows of the Web API client and the behavior that the
// generated table test does not show, with the scenarios of
// crates/ibkit-web/tests/api_flows.rs.
import { expect, test } from "bun:test"
import {
  connect,
  DecodeError,
  HttpStatusError,
  type Input,
  InvalidArgumentError,
  type SingleOrderSubmissionRequest,
  type WebMessage,
  WebOrderRejectedError,
} from "../ts/web.js"
import {
  client,
  jwtClaims,
  mockServer,
  oauth2Client,
  oauth2Config,
  PRIVATE_KEY,
  sessionClient,
} from "./web_mock.js"

const ORDER: Input<SingleOrderSubmissionRequest> = {
  conid: 265598,
  orderType: "LMT",
  price: 150,
  side: "BUY",
  tif: "DAY",
  quantity: 10,
  cOid: "my-1",
  outsideRth: true,
  manualIndicator: false,
  extOperator: "algo1",
}

test("placeConfirmed answers each question and returns the orders", async () => {
  await using server = await mockServer(
    '[{"id":"q1","message":["Price exceeds the 3% constraint."]}]',
    '[{"id":"q2","message":["Are you sure?"],"messageIds":["o163"]}]',
    '[{"order_id":"1234","order_status":"Submitted"}]',
  )
  const placed = await sessionClient(server.root).orders.placeConfirmed("DU1", {
    orders: [ORDER],
    maxReplies: 5,
  })
  expect([placed[0]?.orderId, placed[0]?.orderStatus]).toEqual(["1234", "Submitted"])

  const place = await server.next()
  expect(place.path).toBe("/v1/api/iserver/account/DU1/orders")
  // The wire names of IBKR's order schema.
  const ticket = (place.json() as { orders: Record<string, unknown>[] }).orders[0]!
  expect(ticket).toMatchObject({
    conid: 265598,
    orderType: "LMT",
    cOID: "my-1",
    outsideRTH: true,
    manualIndicator: false,
    extOperator: "algo1",
  })
  expect("acctId" in ticket).toBe(false)
  for (const id of ["q1", "q2"]) {
    const reply = await server.next()
    expect([reply.path, reply.json()]).toEqual([`/v1/api/iserver/reply/${id}`, { confirmed: true }])
  }
})

test("placeConfirmed stops after the reply limit and reports rejections", async () => {
  {
    await using server = await mockServer('[{"id":"q1","message":["Confirm?"]}]')
    const placed = sessionClient(server.root).orders.placeConfirmed("DU1", {
      orders: [ORDER],
      maxReplies: 2,
    })
    await expect(placed).rejects.toBeInstanceOf(InvalidArgumentError)
    await expect(placed).rejects.toThrow("after 2 replies")
  }
  await using server = await mockServer('{"error":"Order rejected: no trading permissions"}')
  const error = await sessionClient(server.root)
    .orders.placeConfirmed("DU1", { orders: [ORDER], maxReplies: 2 })
    .catch((e: unknown) => e)
  expect(error).toBeInstanceOf(WebOrderRejectedError)
  expect((error as WebOrderRejectedError).reason).toContain("no trading permissions")
})

test("answers decode leniently and keep the fields that the spec does not list", async () => {
  await using server = await mockServer(
    '{"authenticated":"true","connected":1,"competing":false,"message":"","fail":"","newField":{"a":1}}',
  )
  const status = await sessionClient(server.root).session.status()
  expect([status.authenticated, status.connected, status.competing]).toEqual([true, true, false])
  expect(status.extra).toEqual({ newField: { a: 1 } })
  // A field that IBKR did not send is null.
  expect(status.serverInfo).toBeNull()
})

test("an answer that does not match its type names the request and the type", async () => {
  await using server = await mockServer('{"authenticated":"perhaps"}')
  const error = await sessionClient(server.root)
    .session.status()
    .catch((e: unknown) => e)
  expect(error).toBeInstanceOf(DecodeError)
  expect(error).toMatchObject({ method: "POST", body: '{"authenticated":"perhaps"}' })
  expect((error as DecodeError).typeName).toContain("BrokerageSessionStatus")
  expect((error as DecodeError).url).toContain("/v1/api/iserver/auth/status")
})

test("an HTTP error status fails with HttpStatusError", async () => {
  await using server = await mockServer("{}")
  const unreachable = await connect({
    baseUrl: "http://127.0.0.1:1/v1/api",
    pacing: false,
    timeout: 2,
  })
  const error = await unreachable.session.status().catch((e: unknown) => e)
  expect(error).toMatchObject({ name: "ConnectionError" })
  const missing = await sessionClient(`${server.root}`)
    .request("GET", "iserver/accounts")
    .catch((e: unknown) => e)
  expect(missing).toEqual({})
  const notFound = Bun.serve({
    port: 0,
    fetch: () => new Response("no such endpoint", { status: 404 }),
  })
  const failed = await sessionClient(`http://127.0.0.1:${notFound.port}`)
    .session.status()
    .catch((e: unknown) => e)
  notFound.stop(true)
  expect(failed).toBeInstanceOf(HttpStatusError)
  expect(failed).toMatchObject({ status: 404, body: "no such endpoint" })
})

test("a request field that the model does not have fails before the request", async () => {
  await using server = await mockServer("{}")
  const placed = sessionClient(server.root).orders.place("DU1", {
    orders: [{ ...ORDER, quantityy: 1 } as Input<SingleOrderSubmissionRequest>],
  })
  await expect(placed).rejects.toBeInstanceOf(InvalidArgumentError)
  await expect(placed).rejects.toThrow('SingleOrderSubmissionRequest has no field "quantityy"')
  // A field of `extra` goes as it is.
  await sessionClient(server.root)
    .orders.place("DU1", { orders: [{ ...ORDER, extra: { isCcyConv: false } }] })
    .catch(() => {})
  expect((await server.next()).json()).toMatchObject({
    orders: [{ isCcyConv: false, cOID: "my-1" }],
  })
})

test("generated methods keep IBKR’s rate limits", async () => {
  await using server = await mockServer("{}")
  // POST iserver/scanner/run: one request per second.
  const web = await connect({ baseUrl: `${server.root}/v1/api` })
  const start = Date.now()
  await web.scanner.run({ body: {} })
  await web.scanner.run({ body: {} })
  expect(Date.now() - start).toBeGreaterThanOrEqual(900)
})

test("connect with OAuth 2.0 credentials opens the brokerage session with the bearer token", async () => {
  await using server = await mockServer('{"access_token":"acc-1","expires_in":600}')
  const web = await connect({
    baseUrl: `${server.root}/v1/api`,
    pacing: false,
    oauth2: oauth2Config(server.root),
  })
  const sso = await server.next()
  expect([sso.path, sso.json()]).toEqual([
    "/gw/api/v1/sso-sessions",
    { ip: "1.2.3.4", credential: "user1" },
  ])
  const init = await server.next()
  expect([init.path, init.headers.get("authorization"), init.json()]).toEqual([
    "/v1/api/iserver/auth/ssodh/init",
    "Bearer acc-1",
    { publish: true, compete: false },
  ])
  expect(web.liveSessionToken).toBe("acc-1")
})

test("the gw and compliance routes sign as IBKR requires", async () => {
  await using server = await mockServer('{"access_token":"acc-1","expires_in":600}')
  const web = oauth2Client(server.root)
  await web.accountManagement.status("U123").catch(() => {})
  const get = await server.next()
  expect([get.path, get.headers.get("authorization")]).toEqual([
    "/gw/api/v1/accounts/U123/status",
    "Bearer acc-1",
  ])
  await web.compliance
    .verifyCsv({ masterAccount: "F100", body: { userName: "u", requestId: "r1", payload: "QQ==" } })
    .catch(() => {})
  const post = await server.next()
  expect(post.path).toBe("/gw/api/v1/restrictions/verify")
  expect(jwtClaims(post.headers.get("authorization")!.replace("Bearer ", "")).accountId).toBe(
    "F100",
  )
  expect([post.headers.get("content-type"), post.json()]).toEqual([
    "text/plain",
    { userName: "u", requestId: "r1", payload: "QQ==" },
  ])
})

test("files come back as bytes", async () => {
  await using server = await mockServer('{"access_token":"acc-1","expires_in":600}', [
    "application/pdf",
    "%PDF-1.7",
  ])
  const web = oauth2Client(server.root)
  const doc = await web.reports.statement({
    body: {
      accountId: "U1",
      startDate: "20260101",
      endDate: "20260131",
      mimeType: "application/pdf",
    },
  })
  expect(doc.type).toBe("file")
  if (doc.type === "file") {
    expect(doc.contentType).toBe("application/pdf")
    expect(new TextDecoder().decode(doc.bytes)).toBe("%PDF-1.7")
  }
})

test("the third-party OAuth 1.0a token requests are RSA-signed", async () => {
  await using server = await mockServer(
    '{"oauth_token":"a1b2c3","oauth_token_secret":"c2VjcmV0","is_true":false}',
  )
  const oauth = {
    consumerKey: "CONS",
    accessToken: "",
    accessTokenSecret: "",
    encryptionKey: "",
    signatureKey: PRIVATE_KEY,
    dhPrime: "ff",
  }
  // The client of `connect` without its session start, which needs an access token.
  const web = client({ baseUrl: `${server.root}/v1/api`, oauth })
  expect(await web.auth.requestToken()).toBe("a1b2c3")
  const request = await server.next()
  const auth = request.headers.get("authorization") ?? ""
  expect([request.method, request.path]).toEqual(["POST", "/v1/api/oauth/request_token"])
  expect(auth).toContain('oauth_callback="oob"')
  expect(auth).toContain('oauth_signature_method="RSA-SHA256"')
  expect(auth).not.toContain("oauth_token=")

  const answer = await web.auth.accessToken({ requestToken: "a1b2c3", verifier: "v9" })
  expect([answer.oauthToken, answer.oauthTokenSecret, answer.isTrue]).toEqual([
    "a1b2c3",
    "c2VjcmV0",
    false,
  ])
  const access = await server.next()
  expect(access.path).toBe("/v1/api/oauth/access_token")
  expect(access.headers.get("authorization")).toContain('oauth_token="a1b2c3"')
  expect(access.headers.get("authorization")).toContain('oauth_verifier="v9"')
})

test("the OAuth 1.0a flows need their credentials", async () => {
  await using server = await mockServer("{}")
  const web = sessionClient(server.root)
  await expect(web.auth.oauth1Init({ compete: false })).rejects.toThrow(
    "needs OAuth 1.0a credentials",
  )
  await expect(web.auth.requestToken()).rejects.toThrow("consumer key")
  await expect(web.auth.accessToken({ requestToken: "t", verifier: "v" })).rejects.toThrow(
    "consumer key",
  )
  const oauth = {
    consumerKey: "k",
    accessToken: "a",
    accessTokenSecret: "s",
    encryptionKey: "bad",
    signatureKey: "bad",
    dhPrime: "ff",
  }
  // connect starts the session, which the bad keys cannot sign.
  await expect(connect({ baseUrl: `${server.root}/v1/api`, oauth })).rejects.toMatchObject({
    name: "OAuthError",
  })
})

test("keepAlive tickles until it is closed", async () => {
  await using server = await mockServer("{}")
  const web = sessionClient(server.root)
  expect(() => web.session.keepAlive(0)).toThrow(InvalidArgumentError)
  const keepAlive = web.session.keepAlive(0.05)
  for (let i = 0; i < 2; i++)
    expect(await server.next()).toMatchObject({ method: "POST", path: "/v1/api/tickle" })
  keepAlive.close()
  await Bun.sleep(100)
  const sent = server.seen.length
  await Bun.sleep(200)
  expect(server.seen.length).toBe(sent)
})

test("stream sends the session of tickle to the WebSocket and yields its messages", async () => {
  const seen: string[] = []
  const server = Bun.serve<{ cookie: string }, never>({
    port: 0,
    hostname: "127.0.0.1",
    fetch(request, srv) {
      const url = new URL(request.url)
      seen.push(`${request.method} ${url.pathname}`)
      if (url.pathname === "/v1/api/ws") {
        srv.upgrade(request, { data: { cookie: request.headers.get("cookie") ?? "" } })
        return undefined
      }
      return Response.json({ session: "abc123" })
    },
    websocket: {
      open(ws) {
        seen.push(`cookie ${ws.data.cookie}`)
        ws.send(JSON.stringify({ topic: "system", success: "user1" }))
      },
      message(ws, text) {
        seen.push(`frame ${text}`)
        ws.send(JSON.stringify({ topic: "smd+265598", "31": "150.5" }))
      },
      close() {
        seen.push("closed")
      },
    },
  })
  const web = sessionClient(`http://127.0.0.1:${server.port}`)
  const messages: WebMessage[] = []
  {
    await using stream = await web.stream({ heartbeat: null, renewMarketData: null })
    stream.subscribeMarketData(265598, ["31"])
    for await (const message of stream) {
      messages.push(message)
      if (message.topic === "smd") break
    }
    // Leaving the loop closed the stream.
    expect(() => stream.subscribePnl()).toThrow("the WebSocket is closed")
  }
  // The socket closed with the stream.
  const deadline = Date.now() + 5000
  while (!seen.includes("closed") && Date.now() < deadline) await Bun.sleep(10)
  server.stop(true)
  expect(seen).toContain("closed")
  expect(seen.slice(0, 2)).toEqual(["POST /v1/api/tickle", "GET /v1/api/ws"])
  expect(seen).toContain("cookie api=abc123")
  expect(seen).toContain('frame smd+265598+{"fields":["31"]}')
  expect(messages.at(-1)).toEqual({
    topic: "smd",
    args: ["265598"],
    data: { topic: "smd+265598", "31": "150.5" },
  })

  const bad = await connect({ baseUrl: "localhost:5000/v1/api" })
  await expect(bad.stream({ session: "s" })).rejects.toThrow("not http:// or https://")
})

test("regulatory snapshot and raw requests reach the session path", async () => {
  await using server = await mockServer("{}")
  const web = sessionClient(server.root)
  await web.market.regulatorySnapshot({ conid: 265598 })
  expect(await server.next()).toMatchObject({
    path: "/v1/api/md/regsnapshot",
    query: [["conid", "265598"]],
  })
  await web.request("GET", "iserver/accounts", { query: { type: "all" } })
  expect(await server.next()).toMatchObject({
    path: "/v1/api/iserver/accounts",
    query: [["type", "all"]],
  })
  await web.gwRequest("GET", "gw/api/v1/echo/https").catch(() => {})
  expect(await web.scanner.hmdsParams()).toEqual({})
  expect((await server.next()).path).toBe("/v1/api/hmds/scanner/params")
})

test("a binary answer comes back as bytes", async () => {
  await using server = await mockServer('{"access_token":"acc-1","expires_in":600}', [
    "application/pdf",
    "%PDF-1.7",
  ])
  const bytes = await oauth2Client(server.root).taxVouchers.download("r1")
  expect(bytes).toBeInstanceOf(Uint8Array)
  expect(new TextDecoder().decode(bytes)).toBe("%PDF-1.7")
})

test("connect without credentials sends no request", async () => {
  await using server = await mockServer("{}")
  await connect({ baseUrl: `${server.root}/v1/api` })
  await Bun.sleep(50)
  expect(server.seen).toEqual([])
})

test("the Flex statement asks the Flex Web Service of flexUrl and checks its period", async () => {
  const seen: string[] = []
  const flex = Bun.serve({
    port: 0,
    hostname: "127.0.0.1",
    fetch(request): Response {
      const url = new URL(request.url)
      seen.push(`${url.pathname}?${url.searchParams}`)
      if (url.pathname.endsWith("/SendRequest")) {
        return new Response(
          `<FlexStatementResponse><Status>Success</Status><ReferenceCode>R1</ReferenceCode><Url>http://127.0.0.1:${flex.port}/flex/GetStatement</Url></FlexStatementResponse>`,
        )
      }
      return new Response('<FlexQueryResponse queryName="q"/>')
    },
  })
  const web = await connect({ flexUrl: `http://127.0.0.1:${flex.port}/flex` })
  const xml = await web.flex.statement("t1", "q1", { period: { days: 7 } })
  flex.stop(true)
  expect(xml).toBe('<FlexQueryResponse queryName="q"/>')
  expect(seen[0]).toStartWith("/flex/SendRequest?")
  expect(seen[0]).toContain("t=t1")
  expect(seen[0]).toContain("q=q1")
  expect(seen[1]).toContain("q=R1")
  await expect(web.flex.statement("t", "q", { period: { days: -1 } })).rejects.toBeInstanceOf(
    InvalidArgumentError,
  )
})

test("the topic methods send the frames of the core builders", async () => {
  const frames: string[] = []
  const server = Bun.serve<undefined, never>({
    port: 0,
    hostname: "127.0.0.1",
    fetch(request, srv) {
      if (new URL(request.url).pathname === "/v1/api/ws") {
        srv.upgrade(request, { data: undefined })
        return undefined
      }
      return Response.json({ session: "s1" })
    },
    websocket: {
      // The session is confirmed with the system message.
      open(ws) {
        ws.send(JSON.stringify({ topic: "system", success: "user1" }))
      },
      message(_ws, text) {
        frames.push(String(text))
      },
    },
  })
  const web = sessionClient(`http://127.0.0.1:${server.port}`)
  await using stream = await web.stream({ heartbeat: null, renewMarketData: null })
  stream.subscribeMarketHistory(265598, { period: "1d", bar: "1hour" })
  stream.unsubscribeMarketHistory("srv-7")
  stream.unsubscribeBookTrader("DU1")
  stream.unsubscribeOrders()
  stream.unsubscribeTrades()
  stream.unsubscribePnl()
  stream.unsubscribeAccountSummary("DU1")
  stream.unsubscribeAccountLedger("DU1")
  stream.submitExercise("ex-1", "submit", { quantity: 2, makeFinal: true })
  stream.submitExercise("ex-1", "cancel")
  const deadline = Date.now() + 3000
  while (frames.length < 10 && Date.now() < deadline) await Bun.sleep(10)
  server.stop(true)
  expect(frames).toEqual([
    'smh+265598+{"period":"1d","bar":"1hour"}',
    "umh+srv-7",
    "ubd+DU1",
    "uor+{}",
    "utr",
    "upl+{}",
    "usd+DU1+{}",
    "uld+DU1+{}",
    'inp+exercise+{"action":"user_input","data":{"id":"ex-1","user_action":"submit","exercise":{"allowed":"not_shown","make_final":true,"value":2.0}}}',
    'inp+exercise+{"action":"user_input","data":{"id":"ex-1","user_action":"cancel"}}',
  ])
})
