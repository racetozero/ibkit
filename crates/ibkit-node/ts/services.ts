// The financial advisor configuration, market scanners, news, Wall Street
// Horizon events and TWS display groups.
import { guard, guarded } from "./errors.js"
import type {
  AdvisorData,
  Bulletin,
  Contract,
  DisplayGroupContract,
  NewsArticle,
  NewsHeadline,
  NewsProvider,
  ScannerSubscription,
  ScanResult,
  TagValue,
  WshFilter,
} from "./models.js"
import type { ConnectionCore, DisplayGroupStreamCore } from "./native.js"
import { request, Subscription, toWire } from "./wire.js"

/** The financial advisor (FA) configuration of an advisor login: account
 * groups and account aliases, as TWS's XML. */
export class Advisor {
  constructor(private readonly core: ConnectionCore) {}

  /** The XML of `data`. */
  read(data: AdvisorData): Promise<string> {
    return request(this.core, "advisor.read", data)
  }

  /** Replace `data` with `xml`, in the format that `read` returns, and wait
   * until TWS has applied it. Returns TWS's confirmation text. */
  replace(data: AdvisorData, xml: string): Promise<string> {
    return request(this.core, "advisor.replace", data, xml)
  }
}

/** Market scanners. */
export class Scanner {
  constructor(private readonly core: ConnectionCore) {}

  /** The XML document of every instrument, location, scan code and filter
   * that TWS knows. It is large (megabytes); look up the codes you need in it. */
  parameters(): Promise<string> {
    return request(this.core, "parameters")
  }

  /** The current result set of `subscription`. */
  scan(subscription: ScannerSubscription): Promise<ScanResult[]> {
    return request(this.core, "scan", subscription)
  }

  /** Stream the result sets of `subscription`. */
  stream(subscription: ScannerSubscription): ScanStream {
    return new ScanStream(guard(() => this.core.scanStream(toWire(subscription))))
  }
}

/** The result sets of a scanner subscription. A reader that falls behind
 * gets the latest result set, not every one. */
export class ScanStream extends Subscription<ScanResult[]> {
  /** Cancel the scanner subscription; a waiting loop ends. */
  close(): void {
    this.core.close()
  }
}

/** News. */
export class News {
  constructor(private readonly core: ConnectionCore) {}

  /** The news providers this login subscribes to. */
  providers(): Promise<NewsProvider[]> {
    return request(this.core, "providers")
  }

  /** The article `articleId` of `provider` (a provider code such as
   * `'BRFG'`), from a headline or a news tick; `options` are TWS's
   * `newsArticleOptions`. */
  article(
    provider: string,
    articleId: string,
    options: { options?: TagValue[] } = {},
  ): Promise<NewsArticle> {
    return request(this.core, "article", provider, articleId, options.options ?? [])
  }

  /** The headlines about the contract `conId` from `providers` (provider
   * codes), newest first, at most `max` (default 10; TWS allows up to 300).
   * `start` and `end` limit the time range; `null` leaves that end open.
   * The range is sent, and the headline times are read, as UTC. `options`
   * are TWS's `historicalNewsOptions`. */
  headlines(
    conId: number,
    providers: string[],
    options: { start?: Date | null; end?: Date | null; max?: number; options?: TagValue[] } = {},
  ): Promise<NewsHeadline[]> {
    const { start = null, end = null, max = 10, options: tags = [] } = options
    return request(this.core, "headlines", conId, providers, start, end, max, tags)
  }

  /** Stream the live news headlines of `contract` from `provider` (a
   * provider code from `providers()`, such as `'BRFG'`). For a provider's
   * broadtape (all its headlines), give its news contract, such as
   * `{ secType: 'NEWS', symbol: 'BRFG:BRFG_ALL', exchange: 'BRFG' }`, and no
   * provider. Open one stream per provider. */
  ticks(contract: Partial<Contract>, options: { provider?: string } = {}): NewsTickStream {
    return new NewsTickStream(
      guard(() => this.core.newsTicks(toWire(contract), options.provider ?? null)),
    )
  }

  /** Stream IB's news bulletins (exchange outages and other notices); with
   * `all`, TWS first sends the bulletins of today. A connection has one
   * bulletin subscription. */
  bulletins(all = false): BulletinStream {
    return new BulletinStream(guard(() => this.core.bulletins(all)))
  }
}

/** News headlines as they come, from `news.ticks`. */
export class NewsTickStream extends Subscription<NewsHeadline> {
  /** Cancel the subscription; a waiting loop ends. */
  close(): void {
    this.core.close()
  }
}

/** IB's news bulletins as they arrive. */
export class BulletinStream extends Subscription<Bulletin> {
  /** Cancel the bulletin subscription; a waiting loop ends. */
  close(): void {
    this.core.close()
  }
}

/** Wall Street Horizon (WSH) corporate events: earnings dates, dividends,
 * conferences, ... It needs a WSH subscription. */
export class Wsh {
  constructor(private readonly core: ConnectionCore) {}

  /** The WSH metadata: the event types and the filter fields that `events`
   * takes, as IB's JSON. */
  meta(): Promise<unknown> {
    // IB's JSON as it is: no field becomes a `Date`.
    return guarded(this.core.request("meta", []))
  }

  /** The events that `filter` selects, one JSON value per event. */
  events(filter: WshFilter): Promise<unknown[]> {
    return guarded(this.core.request("events", [toWire(filter)]))
  }
}

/** TWS display groups. */
export class DisplayGroups {
  constructor(private readonly core: ConnectionCore) {}

  /** The ids of the display groups in TWS (1 to 7, one per color), the most
   * used first. */
  list(): Promise<number[]> {
    return request(this.core, "displayGroups.list")
  }

  /** Follow the display group `groupId`: the stream gives its contract now,
   * then each time the user picks another one in TWS. */
  subscribe(groupId: number): DisplayGroupStream {
    return new DisplayGroupStream(guard(() => this.core.subscribeDisplayGroup(groupId)))
  }
}

/** The contract of one display group as the user changes it. */
export class DisplayGroupStream extends Subscription<DisplayGroupContract> {
  constructor(protected override readonly core: DisplayGroupStreamCore) {
    super(core)
  }

  /** Set the group's contract: every TWS window of the group then shows it.
   * `{ type: 'empty' }` clears the selection; TWS cannot select a combo this way. */
  update(contract: DisplayGroupContract): void {
    guard(() => this.core.update(toWire(contract)))
  }

  /** Unsubscribe from the group; a waiting loop ends. */
  close(): void {
    this.core.close()
  }
}
