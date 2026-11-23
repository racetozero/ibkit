// The Web API client: every operation of IBKR's Web API (Client Portal API),
// grouped in namespaces (`web.orders`, `web.portfolio`, ...), with the
// session's authentication and IBKR's rate limits in the Rust core.
import { guard, guarded } from "../errors.js"
import type { WebClientCore, WebStreamCore } from "../native.js"
import { native } from "../native.js"
import { Subscription } from "../wire.js"
import { Namespaces } from "./api.js"

/** The local Client Portal Gateway. */
export const GATEWAY_URL = "https://localhost:5000/v1/api"
/** IBKR's Web API for OAuth sessions. */
export const OAUTH_URL = "https://api.ibkr.com/v1/api"

/** OAuth 1.0a credentials. Keys are PEM text. */
export interface OAuthConfig {
  consumerKey: string
  accessToken: string
  accessTokenSecret: string
  encryptionKey: string
  signatureKey: string
  dhPrime: string
  dhGenerator?: number
  realm?: string
}

/** OAuth 2.0 (`private_key_jwt`) credentials. `privateKey` is PEM text;
 * `ip` is the public address the requests come from. */
export interface OAuth2Config {
  clientId: string
  keyId: string
  credential: string
  privateKey: string
  ip: string
  scope?: string
  /** The host of the token and `/gw/api` requests (default IBKR's). */
  authUrl?: string
}

export interface ConnectOptions {
  /** Default the local gateway (`GATEWAY_URL`), or `OAUTH_URL` with OAuth. */
  baseUrl?: string
  /** Default: true for localhost (the gateway's own certificate). */
  acceptInvalidCerts?: boolean
  /** Seconds for each request (default 30). */
  timeout?: number
  /** OAuth 1.0a credentials; `connect` starts the session. */
  oauth?: OAuthConfig
  /** OAuth 2.0 credentials; `connect` starts the session. */
  oauth2?: OAuth2Config
  /** Wait as needed to stay within IBKR's rate limits (default on); IBKR
   * blocks an address that exceeds them for 10 to 15 minutes. */
  pacing?: boolean
  /** The Flex Web Service (default IBKR's), for a test server. */
  flexUrl?: string
}

/**
 * A client of IBKR's Web API: the local Client Portal Gateway (`GATEWAY_URL`,
 * the default; log in in its browser page first) or, with `oauth` or
 * `oauth2` credentials, `OAUTH_URL`. With credentials it starts the OAuth
 * session (`auth.oauth1Init` or `auth.oauth2Init`), so the client is ready
 * for requests.
 */
export async function connect(options: ConnectOptions = {}): Promise<Client> {
  const oauth = options.oauth !== undefined || options.oauth2 !== undefined
  const baseUrl = options.baseUrl ?? (oauth ? OAUTH_URL : GATEWAY_URL)
  const core = guard(
    () =>
      new native.WebClientCore({
        baseUrl,
        acceptInvalidCerts: options.acceptInvalidCerts ?? local(baseUrl),
        timeout: options.timeout ?? 30,
        oauth: options.oauth ?? null,
        oauth2: options.oauth2 ?? null,
        pacing: options.pacing ?? true,
        flexUrl: options.flexUrl ?? null,
      }),
  )
  const web = new Client(core)
  if (options.oauth !== undefined) await web.auth.oauth1Init({ compete: false })
  else if (options.oauth2 !== undefined) await web.auth.oauth2Init({ compete: false })
  return web
}

export interface StreamOptions {
  /** The session id; default the one of `POST /tickle`. */
  session?: string
  /** Default the client's OAuth 1.0a access token. */
  oauthToken?: string
  /** Default the client's OAuth 2.0 bearer token. */
  bearerToken?: string
  acceptInvalidCerts?: boolean
  /** Seconds between `tic` heartbeats (default 30); `null` sends none. */
  heartbeat?: number | null
  /** Seconds to wait for IBKR's session confirmation (default 10); `null` does not wait. */
  confirmTimeout?: number | null
  /** Seconds between market data renewals (default 600; IBKR ends a stream
   * 15 minutes after its request); `null` does not renew. */
  renewMarketData?: number | null
}

/** The Flex Web Service period: the one saved in the query, `from` to `to`
 * (`yyyyMMdd`), or the last `days` days. */
export type FlexPeriod = "saved" | { from: string; to: string } | { days: number }

const local = (url: string) => /\/\/(localhost|127\.0\.0\.1)[:/]/.test(url)

/** A client of IBKR's Web API, from `connect`. Its namespaces share the
 * session, the cookies, the OAuth tokens and the rate limits. */
export class Client extends Namespaces {
  /** The Flex Web Service: statements of saved Flex queries. */
  readonly flex: Flex

  constructor(core: WebClientCore) {
    super(core)
    this.flex = new Flex(core)
  }

  /** Open the WebSocket (`wss://<host>/v1/api/ws`) with this client's session. */
  async stream(options: StreamOptions = {}): Promise<WebStream> {
    const seconds = (v: number | null | undefined, fallback: number) =>
      v === undefined ? fallback : v
    const args = {
      session: options.session ?? null,
      oauthToken: options.oauthToken ?? null,
      bearerToken: options.bearerToken ?? null,
      acceptInvalidCerts: options.acceptInvalidCerts ?? false,
      heartbeat: seconds(options.heartbeat, 30),
      confirmTimeout: seconds(options.confirmTimeout, 10),
      renewMarketData: seconds(options.renewMarketData, 600),
    }
    return new WebStream(await guarded(this.core.stream(args)))
  }

  /** Send any request to a `/v1/api` path, for an endpoint that this API
   * does not have, and return the JSON answer. */
  request(
    method: string,
    path: string,
    options: { query?: Record<string, unknown>; body?: unknown } = {},
  ): Promise<unknown> {
    return guarded(this.core.request(method, path, options.query ?? {}, options.body ?? null))
  }

  /** Send any request to a `/gw/api` path with the OAuth 2.0 access token;
   * a POST or PATCH body is sent as a signed JWT. */
  gwRequest(
    method: string,
    path: string,
    options: { query?: Record<string, unknown>; body?: unknown } = {},
  ): Promise<unknown> {
    return guarded(this.core.gwRequest(method, path, options.query ?? {}, options.body ?? null))
  }

  /** The OAuth live session token (1.0a) or bearer token (2.0), when the
   * session has one that has not expired. */
  get liveSessionToken(): string | null {
    return this.core.liveSessionToken()
  }
}

/** One WebSocket message. */
export interface WebMessage {
  /** The topic kind, for example `'smd'`, `'sor'`, `'system'`; `null` without a topic. */
  topic: string | null
  /** The arguments after the topic kind, for example the conid of `smd+265598`. */
  args: string[]
  data: unknown
}

/** The Web API WebSocket: an `AsyncIterable` of its messages, with the
 * subscriptions. Leaving the loop, `close()` or disposing closes it. */
export class WebStream extends Subscription<WebMessage> {
  constructor(protected override readonly core: WebStreamCore) {
    super(core, (message) => message)
  }

  private send(method: string, ...args: unknown[]): void {
    guard(() => this.core.call(method, args))
  }

  /** Send one raw request frame, such as `'smd+265598+{"fields":["31"]}'`. */
  sendRaw(text: string): void {
    this.send("send", text)
  }
  /** Market data of `conid`; renewed until unsubscribed. */
  subscribeMarketData(conid: number, fields: string[]): void {
    this.send("subscribeMarketData", conid, fields)
  }
  unsubscribeMarketData(conid: number): void {
    this.send("unsubscribeMarketData", conid)
  }
  /** Live order updates; `filters` are statuses such as `'submitted'`. */
  subscribeOrders(filters: string[] = []): void {
    this.send("subscribeOrders", filters)
  }
  subscribePnl(): void {
    this.send("subscribePnl")
  }
  /** Trades of the last `days` days (1 to 7), or only new ones. */
  subscribeTrades(realtimeUpdatesOnly = false, days: number | null = null): void {
    this.send("subscribeTrades", realtimeUpdatesOnly, days)
  }
  subscribeAccountSummary(accountId: string): void {
    this.send("subscribeAccountSummary", accountId)
  }
  subscribeAccountLedger(accountId: string): void {
    this.send("subscribeAccountLedger", accountId)
  }
  subscribeBookTrader(accountId: string, conid: number, exchange: string | null = null): void {
    this.send("subscribeBookTrader", accountId, conid, exchange)
  }
  /** Start an option exercise or lapse for the option `conid`. */
  exerciseOptions(conid: number): void {
    this.send("exerciseOptions", conid)
  }
  /** Answer the exercise prompt `id` (of the last `shs+exercise` or
   * `inp+exercise` message): `userAction` is `'submit'` (with `quantity`
   * and `makeFinal`), `'continue'` after a warning, or `'cancel'`. */
  submitExercise(
    id: string,
    userAction: string,
    options: { quantity?: number; makeFinal?: boolean } = {},
  ): void {
    this.send(
      "submitExercise",
      id,
      userAction,
      options.quantity ?? null,
      options.makeFinal ?? false,
    )
  }

  /** Historical bars of `conid` and their updates; `params` may hold
   * `exchange`, `period`, `bar`, `outsideRth`, `source` and `format`. */
  subscribeMarketHistory(conid: number, params: Record<string, unknown> = {}): void {
    this.send("subscribeMarketHistory", conid, params)
  }
  /** Stop the market history of `serverId` (the `serverId` of its messages). */
  unsubscribeMarketHistory(serverId: string): void {
    this.send("unsubscribeMarketHistory", serverId)
  }
  unsubscribeBookTrader(accountId: string): void {
    this.send("unsubscribeBookTrader", accountId)
  }
  unsubscribeOrders(): void {
    this.send("unsubscribeOrders")
  }
  unsubscribeTrades(): void {
    this.send("unsubscribeTrades")
  }
  unsubscribePnl(): void {
    this.send("unsubscribePnl")
  }
  unsubscribeAccountSummary(accountId: string): void {
    this.send("unsubscribeAccountSummary", accountId)
  }
  unsubscribeAccountLedger(accountId: string): void {
    this.send("unsubscribeAccountLedger", accountId)
  }

  /** Close the WebSocket; a waiting loop ends. */
  close(): void {
    this.core.close()
  }
}

/** The Flex Web Service. It uses a Flex token, not the Web API session. */
export class Flex {
  constructor(private readonly core: WebClientCore) {}

  /** The statement of Flex query `queryId` for `period`, as XML. Polls up
   * to 10 times, 5 s apart, while IBKR builds it. */
  statement(
    token: string,
    queryId: string,
    options: { period?: FlexPeriod } = {},
  ): Promise<string> {
    const { period = "saved" } = options
    const wire = typeof period === "string" || "days" in period ? period : { range: period }
    return guarded(this.core.flexStatement(token, queryId, wire))
  }
}
