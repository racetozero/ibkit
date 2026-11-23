// Account values, positions and P&L. Every call asks TWS, so the result is
// current. An empty `account` is the account of `connect({ account })`, or
// the only account of the login.
import { guard } from "./errors.js"
import type {
  AccountSnapshot,
  AccountTag,
  AccountValue,
  FamilyCode,
  Pnl,
  PortfolioItem,
  Position,
} from "./models.js"
import type { ConnectionCore, LatestStreamCore, StreamCore } from "./native.js"
import { fromWire, request, Subscription } from "./wire.js"

/** Account data. */
export class Account {
  constructor(private readonly core: ConnectionCore) {}

  /** The account summary of the accounts in `group` (`null`: every account
   * of the login; or the name of an advisor group) for `tags` (empty: every
   * tag except the ledgers). */
  summary(group: string | null = null, tags: AccountTag[] = []): Promise<AccountValue[]> {
    return request(this.core, "summary", group, tags)
  }

  /** The values and the portfolio of `account`. TWS sends account updates
   * for one account per connection. */
  values(account = ""): Promise<AccountSnapshot> {
    return request(this.core, "values", account)
  }

  /** The values of `account` in `modelCode` (an advisor model; empty for
   * none). An empty `account` with a model gives the model's values of
   * every account. With `ledgerAndNlv`, only the cash ledger and the net
   * liquidation value. */
  modelValues(
    account: string,
    modelCode: string,
    options: { ledgerAndNlv?: boolean } = {},
  ): Promise<AccountValue[]> {
    return request(this.core, "modelValues", account, modelCode, options.ledgerAndNlv ?? false)
  }

  /** `summary`, then each change as TWS sends it. */
  summaryStream(group: string | null = null, tags: AccountTag[] = []): AccountValueStream {
    return new AccountValueStream(guard(() => this.core.summaryStream(group, tags)))
  }

  /** `modelValues`, then each change as TWS sends it. */
  modelValuesStream(
    account: string,
    modelCode: string,
    options: { ledgerAndNlv?: boolean } = {},
  ): AccountValueStream {
    return new AccountValueStream(
      guard(() => this.core.modelValuesStream(account, modelCode, options.ledgerAndNlv ?? false)),
    )
  }

  /** The values, portfolio and update time of `account` as they change;
   * `latest` is the snapshot now. TWS allows one account update
   * subscription per connection: a second one fails, and so does `values`
   * while it is open. */
  updates(account = ""): AccountUpdateStream {
    return new AccountUpdateStream(guard(() => this.core.accountUpdates(account)))
  }

  /** The positions of every account of the login, then each change;
   * `latest` is the positions now. TWS allows one position subscription per
   * connection: a second one fails, and so does `positions` while it is open. */
  positionsStream(): PositionStream {
    return new PositionStream(guard(() => this.core.positionsStream()))
  }

  /** `modelPositions`, then each change as TWS sends it. */
  modelPositionsStream(account: string, modelCode: string): ModelPositionStream {
    return new ModelPositionStream(guard(() => this.core.modelPositionsStream(account, modelCode)))
  }

  /** The positions of every account of the login. */
  positions(): Promise<Position[]> {
    return request(this.core, "positions")
  }

  /** The positions of `account` in `modelCode` (an advisor model; empty for
   * none). An empty `account` with a model gives the model's positions in
   * every account. */
  modelPositions(account: string, modelCode: string): Promise<Position[]> {
    return request(this.core, "modelPositions", account, modelCode)
  }

  /** Stream the P&L of `account` in `modelCode` (empty for none). TWS sends
   * it about once a second. */
  pnl(account = "", modelCode = ""): PnlStream {
    return new PnlStream(guard(() => this.core.pnl(account, modelCode)))
  }

  /** Stream the P&L of the position in contract `conId` of `account` in
   * `modelCode` (empty for none). */
  positionPnl(conId: number, options: { account?: string; modelCode?: string } = {}): PnlStream {
    return new PnlStream(
      guard(() => this.core.positionPnl(options.account ?? "", options.modelCode ?? "", conId)),
    )
  }

  /** The family code of each account of the login. */
  familyCodes(): Promise<FamilyCode[]> {
    return request(this.core, "familyCodes")
  }
}

/** P&L updates of an account or a position. A reader that falls behind gets
 * the latest P&L, not every one. */
export class PnlStream extends Subscription<Pnl> {
  constructor(protected override readonly core: LatestStreamCore) {
    super(core)
  }

  /** The P&L now, without waiting. */
  get latest(): Pnl {
    return fromWire(this.core.latest())
  }

  /** Cancel the P&L subscription; a waiting loop ends. */
  close(): void {
    this.core.close()
  }
}

/** Account values as TWS sends them, from `summaryStream` or
 * `modelValuesStream`. */
export class AccountValueStream extends Subscription<AccountValue> {
  constructor(core: StreamCore) {
    super(core)
  }

  /** Cancel the subscription; a waiting loop ends. */
  close(): void {
    this.core.close()
  }
}

/** A change to the account of `account.updates`: a value, a portfolio item,
 * or the time of TWS's last update (`HH:MM:SS` in the time zone of TWS). */
export type AccountUpdate =
  | { type: "value"; value: AccountValue }
  | { type: "portfolio"; item: PortfolioItem }
  | { type: "time"; time: string }

/** The changes to one account, from `account.updates`. */
export class AccountUpdateStream extends Subscription<AccountUpdate> {
  constructor(protected override readonly core: LatestStreamCore) {
    super(core)
  }

  /** The values and the portfolio now, without waiting. */
  get latest(): AccountSnapshot {
    return fromWire(this.core.latest())
  }

  /** Cancel the subscription; a waiting loop ends. */
  close(): void {
    this.core.close()
  }
}

/** The positions and their changes, from `account.positionsStream`. */
export class PositionStream extends Subscription<Position> {
  constructor(protected override readonly core: LatestStreamCore) {
    super(core)
  }

  /** The positions now, without waiting. */
  get latest(): Position[] {
    return fromWire(this.core.latest())
  }

  /** Cancel the subscription; a waiting loop ends. */
  close(): void {
    this.core.close()
  }
}

/** The positions of an account and model and their changes, from
 * `account.modelPositionsStream`. */
export class ModelPositionStream extends Subscription<Position> {
  constructor(core: StreamCore) {
    super(core)
  }

  /** Cancel the subscription; a waiting loop ends. */
  close(): void {
    this.core.close()
  }
}
