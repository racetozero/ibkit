// Loader and type declarations of the native addon (src/lib.rs).
import { createRequire } from "node:module"

/** Plain JSON data as the addon returns it. */
export type Json = any // eslint-disable-line @typescript-eslint/no-explicit-any

/** A Web API client (src/web.rs). */
export interface WebClientCore {
  /** The generated method `op` (`namespace.method`) with its serde-form arguments. */
  call(op: string, args: unknown[]): Promise<Json>
  request(method: string, path: string, query: Json, body: Json): Promise<Json>
  gwRequest(method: string, path: string, query: Json, body: Json): Promise<Json>
  keepAlive(every: number): KeepAliveCore
  stream(args: Json): Promise<WebStreamCore>
  flexStatement(token: string, queryId: string, period: Json): Promise<string>
  liveSessionToken(): string | null
}

export interface KeepAliveCore {
  close(): void
}

export interface WebStreamCore extends StreamCore {
  call(method: string, args: unknown[]): Json
}

export interface FakeTwsCore {
  readonly port: number
  /** The requests that the rules saw (not the START_API of each connection). */
  requests(): string[][]
  /** The next request with this message id since the last call, START_API included. */
  nextRequestWithId(msgId: number): Promise<string[] | null>
  /** The version range and connect options of the last handshake. */
  handshake(): string | null
  send(fields: string[]): void
  close(): void
}

export interface FakeFixCore {
  readonly port: number
  /** The next application message from the client, or `null` after `timeoutMs`. */
  next(timeoutMs: number): Promise<{ msgType: string; fields: [number, string][] } | null>
  send(msgType: string, fields: [number, string][]): void
  dropConnection(): Promise<void>
  close(): void
}

/** A stream of the client APIs (src/stream.rs). */
export interface StreamCore {
  /** The next item, or `null` once the stream is closed or ended. */
  next(): Promise<Json | null>
  close(): void
}

export interface LatestStreamCore extends StreamCore {
  latest(): Json
}

export interface DisplayGroupStreamCore extends StreamCore {
  update(contract: Json): void
}

/** A connection of the client API (src/client.rs). */
export interface ConnectionCore {
  isConnected(): boolean
  close(): Promise<void>
  accounts(): string[]
  serverVersion(): number
  request(method: string, args: unknown[]): Promise<Json>
  call(method: string, args: unknown[]): Json
  stream(contract: Json, options: Json): LatestStreamCore
  depth(contract: Json, options: Json): LatestStreamCore
  ticks(contract: Json, kind: string, options: Json): StreamCore
  bars(contract: Json, options: Json): StreamCore
  historyStream(contract: Json, period: Json, barSize: string, options: Json): StreamCore
  pnl(account: string, modelCode: string): LatestStreamCore
  positionPnl(account: string, modelCode: string, conId: number): LatestStreamCore
  scanStream(subscription: Json): StreamCore
  bulletins(all: boolean): StreamCore
  summaryStream(group: string | null, tags: Json): StreamCore
  modelValuesStream(account: string, modelCode: string, ledgerAndNlv: boolean): StreamCore
  accountUpdates(account: string): LatestStreamCore
  positionsStream(): LatestStreamCore
  modelPositionsStream(account: string, modelCode: string): StreamCore
  newsTicks(contract: Json, provider: string | null): StreamCore
  orderBound(): StreamCore
  subscribeDisplayGroup(groupId: number): DisplayGroupStreamCore
  place(contract: Json, order: Json): TradeHandleCore
  openTrades(): TradeHandleCore[]
  allOpen(): Promise<TradeHandleCore[]>
}

export interface TradeHandleCore {
  orderId(): number
  contract(): Json
  /** The order as last sent, in the wire form. */
  order(): Json
  status(): string
  filled(): number
  remaining(): number
  avgFillPrice(): number | null
  fills(): Json[]
  done(): Promise<string>
  updates(): StreamCore
  modify(order: Json): void
  cancel(): void
  cancelWith(options: Json): void
  orderState(): Json
  lastFillPrice(): number | null
  whyHeld(): string | null
  marketCapPrice(): number | null
  advancedReject(): string | null
}

/** A FIX session of the FIX client API (src/fix.rs). */
export interface FixClientCore {
  account(): string
  isConnected(): boolean
  close(): void
  place(contract: Json, order: Json, extras?: Json): FixTradeCore
  placeCombo(contract: Json, legs: Json, order: Json, extras: Json): FixTradeCore
  exercise(contract: Json, order: Json, kind: string, revocable: boolean): FixTradeCore
  preview(contract: Json, order: Json): Promise<Json>
  status(): Promise<FixTradeCore[]>
  open(): FixTradeCore[]
  allocate(
    action: "send" | "replace" | "cancel",
    allocId: string | null,
    allocation: Json,
  ): Promise<Json>
  feed(kind: "bulletins" | "reports" | "messages" | "acks"): StreamCore
  send(msgType: string, fields: [number, string][]): void
}

export interface FixTradeCore {
  clOrdId(): string
  clOrdIds(): string[]
  orderId(): string
  contract(): Json
  order(): Json
  status(): string
  filled(): number
  remaining(): number
  avgFillPrice(): number | null
  fills(): Json[]
  reports(): Json[]
  done(): Promise<string>
  updates(): StreamCore
  modify(order: Json): Promise<void>
  pause(): Promise<void>
  resume(): Promise<void>
  cancel(): Promise<void>
  refresh(): Promise<string>
}

export interface Native {
  /** `sign` answers the verification challenge, called as `sign(null, challenge)`. */
  connect(args: Json, sign?: (error: unknown, challenge: Json) => Json): Promise<ConnectionCore>
  fixConnect(args: Json): Promise<FixClientCore>
  fixOrder(method: string, order: Json | null, args: unknown[]): Json
  WebClientCore: new (args: Json) => WebClientCore
  fakeTws(args?: Json): Promise<FakeTwsCore>
  fakeFix(): Promise<FakeFixCore>
  version(): string
}

/** The addon: `ibkit.node` at the package root when built from source
 * (`bun run build:native`), else the build for this platform that the npm
 * package ships in `native/<platform>-<arch>/`. */
export const native: Native = (() => {
  const require = createRequire(import.meta.url)
  try {
    return require("../ibkit.node")
  } catch (local) {
    const shipped = `../native/${process.platform}-${process.arch}/ibkit.node`
    try {
      return require(shipped)
    } catch (installed) {
      throw new Error(
        `The ibkit native addon did not load on ${process.platform}-${process.arch}. ../ibkit.node: ${(local as Error).message}. ${shipped}: ${(installed as Error).message}. The npm package has addons for darwin-arm64, darwin-x64, linux-x64 and linux-arm64 (glibc) and win32-x64; on another platform, build the addon with \`bun run build:native\`.`,
      )
    }
  }
})()
