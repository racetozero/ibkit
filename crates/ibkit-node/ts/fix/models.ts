// The data of the FIX API: what IB sends, as plain objects with camelCase
// fields. FIX values that IB sends as text (OrdStatus, Side, ...) stay text.
//
// The unions below separate their object members with commas:
// scripts/check_api_map.py reads a union's variants up to its first semicolon,
// and `// prettier-ignore` keeps the formatter from changing them.
import { Contract as Contracts } from "../models.js"
import type { Contract as WireContract } from "../tws_models.js"

/** A financial instrument in IB's form; the fields below are the ones IB's
 * FIX tags carry first. Build one with `Contract.stock(...)` and the other
 * constructors of the TWS API. */
export interface Contract extends WireContract {
  /** ContractID (6008): with it IB needs no other field. */
  conId: number
  /** SecurityType (167): `STK`, `OPT`, `FUT`, `CASH` (on IDEALPRO), `CMDTY`,
   * `CFD`, `FUND` (on FUNDSERV), `CRYPTO` (on PAXOS), `BAG` (a combo). */
  secType: string | null
  /** ExDestination (100): `SMART`, `IBUSOPT` for US options, ... */
  exchange: string | null
  /** SecurityID (48) with `secIdType` as IDSource (22): a CUSIP, ISIN or FIGI. */
  secId: string | null
  /** IB's local symbol (6035) of a derivative. */
  localSymbol: string | null
}

export const Contract = Contracts

/** Where an order is in its life. `filled`, `cancelled` and `inactive` are done. */
export type TradeStatus =
  | "pendingSubmit"
  | "preSubmitted"
  | "submitted"
  | "pendingCancel"
  | "filled"
  | "cancelled"
  | "inactive"

/** The margin and commission preview of a what-if order (6091=1); a number
 * IB did not send is `null`. */
export interface WhatIf {
  initMargin: number | null
  maintMargin: number | null
  equityWithLoan: number | null
  initMarginBefore: number | null
  maintMarginBefore: number | null
  equityWithLoanBefore: number | null
  /** Empty when IB sent none. */
  marginCurrency: string
  commission: number | null
  minCommission: number | null
  maxCommission: number | null
  /** Empty when IB sent none. */
  commissionCurrency: string
  maxOrderSize: number | null
  marketPrice: number | null
  /** Empty when IB sent none. */
  warningText: string
}

/** An ExecutionReport (35=8), with IB's own fields. */
export interface ExecutionReport {
  orderId: string
  clOrdId: string
  origClOrdId: string
  execId: string
  /** 0 new, 1 bust (cancel), 2 restatement (correct), 3 status. */
  execTransType: string
  /** ExecID of the busted or restated execution. */
  execRefId: string
  execType: string
  ordStatus: string
  ordRejReason: string
  execRestatementReason: string
  symbol: string
  localSymbol: string | null
  securityType: string
  side: string
  orderQty: number
  leavesQty: number
  cumQty: number
  avgPx: number
  lastShares: number
  lastPx: number
  lastMkt: string
  price: number
  account: string
  /** TransactTime (60), UTC `yyyymmdd-hh:mm:ss[.sss]`. */
  transactTime: string
  text: string
  /** 1 single security, 2 leg of a multileg order, 3 the multileg order. */
  multiLegReportingType: string
  legRefId: string
  /** IB's `leg:legs` (6013), `-1` for the combo itself. */
  comboLegInfo: string
  /** `'SLAL'` while no shares are located for a short sale (6236). */
  shortSellAvailability: string
  /** An IB liquidation trade (6959=1). */
  liquidation: boolean
  /** `OP`, `DRIP` or `FRAC` (8093). */
  orphanTradeType: string
  clearingFirm: string
  clearingAccount: string
  /** Settlement date of FX trades (64), `YYYYMMDD`. */
  settleDate: string
  /** `'Y'` once a contingent order is working (636). */
  workingIndicator: string
  /** The message may repeat one sent under another sequence number (97). */
  possResend: boolean
  /** 1 added, 2 removed, 3 routed out (851, when enabled for the session). */
  lastLiquidityInd: string
  /** Execution id of the venue (6568). */
  exchangeExecId: string
  /** When a GTC order expires at IB (6596). */
  gtcExpireTime: string
  /** Exchanges where the order takes part in a BOX PIP auction (6273). */
  pipExchanges: string
  /** 1 exercise, 2 lapse, 100 assigned, 101 auto-exercised, 102 expired (6809). */
  optionExerciseType: string
  currency: string
  /** OrdType (40) as IB sends it (`1` market, `2` limit, `P` pegged, ...). */
  ordType: string
  stopPx: number
  timeInForce: string
  /** SecurityExchange (207) and ExDestination (100), sent on fills. */
  securityExchange: string
  exDestination: string
  /** Exchange of the execution (6004). */
  exchange: string | null
  maturityMonthYear: string
  maturityDay: string
  /** `'0'` put, `'1'` call. */
  putOrCall: string
  strikePrice: number
  whatIf: WhatIf
}

/** One execution of an order. */
export interface Fill {
  execId: string
  /** TransactTime (60); the time the report arrived when IB sent none
   * or an invalid one (the raw text is `report.transactTime`). */
  time: Date
  shares: number
  price: number
  /** Where it executed (30); the clearing house for exercises and assignments. */
  market: string
  /** LegRefID (654) of a combo leg fill; empty for the order itself. */
  leg: string
  /** The ExecutionReport of the fill. */
  report: ExecutionReport
}

/** A change to a trade: a new status, a fill, a fill that IB busted
 * (ExecTransType 1; it is gone from `trade.fills`), or a fill that IB
 * corrected (ExecTransType 2). */
// prettier-ignore
export type TradeUpdate = { type: 'busted', execId: string } | { type: 'corrected', execId: string, fill: Fill } | { type: 'status', status: TradeStatus } | { type: 'fill', fill: Fill }

/** A News/Bulletin message (35=B): system and exchange status. */
export interface Bulletin {
  headline: string
  dailyNewId: string
  /** Urgency (61). */
  urgency: "normal" | "flash" | "background"
  /** The exchange the bulletin is about (207); empty or `ALL` for all. */
  exchange: string | null
}

/** AllocStatus (87) of an allocation ack: IB has the instruction and
 * decides after the allocation deadline (`received`), or it accepted or
 * rejected it. */
export type AllocStatus = "received" | "accepted" | "rejected" | "unknown"

/** An AllocationAck (35=P). */
export interface AllocationAck {
  allocId: string
  tradeDate: string
  /** 0 accepted, 1 rejected, 3 received; see `status`. */
  allocStatus: string
  rejectCode: string
  text: string
  status: AllocStatus
}

/** A post-trade allocation between clearing brokers (35=J). */
export interface Allocation {
  contract: Partial<WireContract>
  /** `BUY`, `SELL` or `SSHORT`. */
  action: string
  /** All shares allocated (53). */
  quantity: number
  /** The average price of all fills in the symbol and side (6). */
  avgPrice: number
  /** `YYYYMMDD` (75). */
  tradeDate: string
  /** `[clearing broker, quantity]` pairs (79, 80). */
  brokers: [broker: string, quantity: number][]
}

/** A raw FIX application message; the session adds the header. */
export interface Message {
  msgType: string
  fields: [tag: number, value: string][]
}
