// TWS messages and fake TWS server rules (server version 178), shared by the
// test files: the scenarios of crates/ibkit/tests/support/mod.rs. In reply
// fields `{n}` is request field `n`. Requests with a version field have the
// symbol at field 4, others at 3; the symbol picks the scenario.
import { afterEach, beforeEach } from "bun:test"
import { type Client, connect } from "../ts/index.js"
import { native } from "../ts/native.js"
import type { FakeTwsCore } from "../ts/native.js"

export const MAX = "1.7976931348623157e308"
export const ACCOUNT = "DU123456"
/** The account whose updates include a portfolio. */
export const PORTFOLIO_ACCOUNT = "DU777"
export const m = (...fields: unknown[]) => fields.map(String)

type Rule = { msgId: string; when?: [number, string][]; once?: boolean; reply: string[][] }

// prettier-ignore
export const openOrder = (status: string, symbol = 'AAPL', whatIf = false, initMarginChange = '') => [
  ...m(5, '{1}', 265598, symbol, 'STK', '', 0, '', '', 'SMART', 'USD', symbol, 'NMS', 'BUY', 100, 'LMT', 150, '', 'DAY', '', ACCOUNT, 'O', 0, '', 1, 777, 0, 0, 0, '', ''),
  ...m('', '', '', '', '', '', '', '', 0, '', -1),
  ...m(0, '', '', '', '', '', 0, 0, 0, 0, '', 0, 0, 0, '', 0, 0),
  ...m('', 0, '', '', 0, 0, '', '', '', '', '', 0, 0, 0, '', '', '', '', 0, '', '', 0, 0, ''),
  ...m(0, Number(whatIf), status, '', '', '', initMarginChange, '', '', '', '', '', 1.5, '', '', 'USD', ''),
  ...m(0, 0, 0, '', MAX, MAX, MAX, MAX, MAX, MAX, 0, '', '', '', MAX, 0, 0, 0, 0, '', '', 0, '', '', '', '', ''),
]
export const orderStatus = (
  id: string,
  status: string,
  filled: number,
  remaining: number,
  avg: number,
) => m(3, id, status, filled, remaining, avg, 777, 0, avg, 1, "", 0)
// prettier-ignore
export const CONTRACT_AAPL = m('AAPL', 'STK', '', 0, '', 'SMART', 'USD', 'AAPL', 'NMS', 'NMS', 265598, 0.01, 1, 'LMT', 'SMART,NASDAQ', 1, 0, 'APPLE INC', 'NASDAQ', '', 'Technology', '', '', 'US/Eastern', '', '', '', '', 0, 1, 'AAPL', '', '26', '', 'COMMON', 0.0001, 0.0001, 100)

/** The answer to an AAPL limit order: Submitted, a fill of 100 at 150, Filled, the commission. */
// prettier-ignore
export const FILLED_ORDER = [
  openOrder('Submitted'),
  orderStatus('{1}', 'Submitted', 0, 100, 0),
  m(11, -1, '{1}', 265598, 'AAPL', 'STK', '', 0, '', '', 'ISLAND', 'USD', 'AAPL', 'NMS', 'e1', '20260102 10:00:00', ACCOUNT, 'ISLAND', 'BOT', 100, 150, 777, 1, 0, 100, 150, '', '', '', '', 1, 0),
  orderStatus('{1}', 'Filled', 100, 0, 150),
  m(59, 1, 'e1', 1.0, 'USD', MAX, MAX, ''),
]

/** Bid 150.25 x 300, ask 150.5 x 200, last 150.4, volume 12345. */
export const TICKS = [
  m(1, 6, "{2}", 1, 150.25, 300, 1),
  m(1, 6, "{2}", 2, 150.5, 200, 1),
  m(1, 6, "{2}", 4, 150.4, 5, 0),
  m(2, 6, "{2}", 8, 12345),
]

const error = (reqField: number, code: number, message: string) =>
  m(4, 2, `{${reqField}}`, code, message, "")

/** EXECUTION_DATA of an AAPL execution for the request in field 2. */
// prettier-ignore
const execution = (execId: string, side: string) =>
  m(11, '{2}', 0, 265598, 'AAPL', 'STK', '', 0, '', '', 'ISLAND', 'USD', 'AAPL', 'NMS', execId, '20260102 10:00:00', ACCOUNT, 'ISLAND', side, 100, 150, 778, 1, 0, 100, 150, '', '', '', '', 1, 0)

// prettier-ignore
const COMPLETED_ORDER = [
  ...m(101, 265598, 'AAPL', 'STK', '', 0, '', '', 'SMART', 'USD', 'AAPL', 'NMS', 'BUY', 100, 'LMT', 150.5, '', 'DAY', '', ACCOUNT, 'O', 0, 'ref', 1234567890, 0, 0, 0, ''),
  ...m('', '', '', '', '', '', '', '', 0, '', -1),
  ...m('', '', '', '', '', '', 0, 0, '', 0, 0),
  ...m('', 0, '', '', 0, 0, '', ''),
  ...m('', 0, 0, 0, '', '', '', ''),
  ...m('', '', 0, 0, '', 0, 'Filled', 0, 0, 0),
  ...m('', '', '', 0, 0, '', 100, 0, 0, '', 0, 0, 0, '20260102 10:00:00 America/New_York', 'Filled Size: 100'),
  ...m('', '', '', '', ''),
]

/** An open order of client id 7 (field 24) with permId 888 (field 25). */
const OTHER_CLIENT_ORDER = openOrder("Submitted", "OTHER").map((f, i) =>
  i === 1 ? "2001" : i === 24 ? "7" : i === 25 ? "888" : f,
)

/** Market data, history and contract reference data. */
// prettier-ignore
const MARKET_RULES: Rule[] = [
  // REQ_MKT_DATA: an option with model, bid and ask computations; field 17 is the snapshot flag.
  { msgId: '1', when: [[4, 'OPTQ'], [17, '1']], reply: [
    m(1, 6, '{2}', 1, 2.4, 10, 1), m(1, 6, '{2}', 2, 2.6, 12, 1),
    m(21, '{2}', 10, 0, 0.29, 0.49, 2.4, 0, 0.05, 0.1, -0.02, 150),
    m(21, '{2}', 11, 0, 0.31, 0.51, 2.6, 0, 0.05, 0.1, -0.02, 150),
    m(21, '{2}', 13, 0, 0.3, 0.5, 2.5, 0.1, 0.05, 0.12, -0.03, 150),
    m(81, '{2}', 0.01, 'a6', 3), m(57, 1, '{2}'),
  ] },
  // REQ_MKT_DATA with generic ticks.
  { msgId: '1', when: [[4, 'GENT']], reply: [
    m(1, 6, '{2}', 1, 150.25, 300, 1), m(2, 6, '{2}', 29, 1000), m(2, 6, '{2}', 30, 800), m(2, 6, '{2}', 89, 50000),
    m(45, 6, '{2}', 23, 0.25), m(45, 6, '{2}', 24, 0.3), m(45, 6, '{2}', 54, 12000), m(1, 6, '{2}', 37, 150.3, 0, 0),
  ] },
  { msgId: '1', when: [[4, 'NOPERM']], reply: [error(2, 354, 'Requested market data is not subscribed.')] },
  // A news tick (TICK_NEWS) and a rerouted CFD (REROUTE_MKT_DATA_REQ).
  { msgId: '1', when: [[4, 'NEWSX']], reply: [m(84, '{2}', 1767225600000, 'BRFG', 'BRFG$9', 'Apple news', 'K:1.0')] },
  { msgId: '1', when: [[4, 'CFD']], reply: [m(91, '{2}', 265598, 'SMART')] },
  // RT volume (TICK_STRING 48), halted (TICK_GENERIC 49) and an EFP (TICK_EFP 38).
  { msgId: '1', when: [[4, 'RTQ']], reply: [
    m(46, 6, '{2}', 48, '150.5;100;1767225600000;5000;150.4;true'), m(45, 6, '{2}', 49, 1),
    m(47, 6, '{2}', 38, 12.5, '12.5', 150.2, 30, '20260320', 0.5, 0.75),
  ] },
  { msgId: '1', when: [[17, '1']], reply: [...TICKS, m(57, 1, '{2}')] },
  { msgId: '1', reply: TICKS },
  // REQ_MKT_DEPTH: inserts and a delete move the rows below them.
  { msgId: '10', when: [[4, 'BOOK']], reply: [
    m(13, 1, '{2}', 0, 'NSDQ', 0, 1, 150.2, 100, 1), m(13, 1, '{2}', 0, 'ARCA', 0, 1, 150.25, 300, 1),
    m(13, 1, '{2}', 0, 'NSDQ', 0, 0, 150.5, 200, 1), m(13, 1, '{2}', 1, 'IEX', 0, 1, 150.22, 50, 1),
    m(13, 1, '{2}', 0, '', 2, 1, 150.25, 0, 1), m(13, 1, '{2}', 1, 'NSDQ', 1, 1, 150.21, 150, 1),
  ] },
  // REQ_MKT_DEPTH: level 1 depth, reset by error 317.
  { msgId: '10', when: [[4, 'RESET']], reply: [
    m(12, 1, '{2}', 0, 0, 1, 150.2, 100),
    error(2, 317, 'Market depth data has been RESET. Please empty deep book contents before applying any new entries.'),
    m(12, 1, '{2}', 0, 0, 0, 150.5, 200),
  ] },
  { msgId: '10', when: [[4, 'NODEPTH']], reply: [error(2, 309, 'Max number (3) of market depth requests has been reached')] },
  { msgId: '82', reply: [m(80, 2, 'ISLAND', 'STK', '', 'Deep2', 1, 'ARCA', 'STK', 'NYSE', 'Deep', '')] },
  // REQ_TICK_BY_TICK_DATA: [97, reqId, conId, symbol, ...].
  { msgId: '97', when: [[3, 'NOTICKS']], reply: [error(1, 10190, 'Max number of tick-by-tick requests has been reached.')] },
  { msgId: '97', reply: [
    m(99, '{1}', 2, 1767225600, 150.5, 100, 2, 'ISLAND', ''),
    m(99, '{1}', 3, 1767225601, 150.4, 150.6, 10, 20, 0),
    m(99, '{1}', 4, 1767225602, 150.5),
  ] },
  // REQ_REAL_TIME_BARS: [50, 3, reqId, conId, symbol, ...].
  { msgId: '50', when: [[4, 'MIDBARS']], reply: [m(50, 3, '{2}', 1767225605, 150.1, 150.3, 150.0, 150.2, -1, -1, -1)] },
  // A bust event: TWS asks to subscribe again.
  { msgId: '50', when: [[4, 'BUST']], once: true, reply: [
    error(2, 10225, 'Bust event occurred, current subscription is deactivated. Please resubscribe real-time bars immediately.'),
  ] },
  { msgId: '50', when: [[4, 'BUST']], reply: [m(50, 3, '{2}', 1767225610, 1, 2, 0.5, 1.5, 100, 1.2, 10)] },
  { msgId: '50', reply: [m(50, 3, '{2}', 1767225600, 1, 2, 0.5, 1.5, 100, 1.2, 10)] },
  // REQ_HISTORICAL_DATA: [20, reqId, conId, symbol, ...]; requests that TWS does not answer.
  ...['20', '87', '88', '96'].map((msgId) => ({ msgId, when: [[3, 'SLOW']] as [number, string][], reply: [] })),
  { msgId: '20', when: [[3, 'INTRA']], reply: [
    m(17, '{1}', 's', 'e', 2, 1767225600, 150.1, 150.3, 150.0, 150.2, -1, -1, -1, 1767229200, 150.2, 150.6, 150.1, 150.5, 1000, 150.4, 12),
  ] },
  { msgId: '20', when: [[3, 'SCHED']], reply: [
    m(106, '{1}', '20260102-09:30:00', '20260105-16:00:00', 'US/Eastern', 2, '20260102-09:30:00', '20260102-16:00:00', '20260102', '20260105-09:30:00', '20260105-16:00:00', '20260105'),
  ] },
  { msgId: '20', when: [[3, 'NOHIST']], reply: [error(1, 162, 'Historical Market Data Service error message:HMDS query returned no data')] },
  // keepUpToDate (the field before the chart options) adds two updates.
  { msgId: '20', when: [[-2, '1']], reply: [
    m(17, '{1}', 'a', 'b', 2, '20260102', 1, 2, 0.5, 1.5, 100, 1.2, 10, '20260105', 1.5, 2.5, 1, 2, 200, 1.8, 20),
    m(90, '{1}', 21, '20260105', 1.5, 2.2, 2.6, 1, 1.9, 210),
    m(90, '{1}', 1, '20260106', 2.2, 2.3, 2.4, 2.1, 2.25, 10),
  ] },
  { msgId: '20', reply: [m(17, '{1}', 'a', 'b', 2, '20260102', 1, 2, 0.5, 1.5, 100, 1.2, 10, '20260105', 1.5, 2.5, 1, 2, 200, 1.8, 20)] },
  { msgId: '87', when: [[3, 'EARLY']], reply: [m(88, '{1}', 345479400)] },
  { msgId: '88', when: [[3, 'HISTO']], reply: [m(89, '{1}', 2, 150.0, 100, 150.5, 200)] },
  // REQ_HISTORICAL_TICKS: the answer follows whatToShow (field 18).
  { msgId: '96', when: [[3, 'TICKS'], [18, 'TRADES']], reply: [
    m(98, '{1}', 2, 1767225600, 0, 150.5, 100, 'ISLAND', '', 1767225601, 2, 150.6, 50, 'ARCA', 'I', 1),
  ] },
  { msgId: '96', when: [[3, 'TICKS'], [18, 'BID_ASK']], reply: [m(97, '{1}', 1, 1767225600, 2, 150.4, 150.6, 10, 20, 1)] },
  { msgId: '96', when: [[3, 'TICKS']], reply: [m(96, '{1}', 1, 1767225600, 0, 150.5, 0, 1)] },
  // REQ_CALC_IMPLIED_VOLAT and REQ_CALC_OPTION_PRICE: [54|55, 3, reqId, conId, symbol, ...].
  ...['54', '55'].map((msgId) => ({ msgId, when: [[4, 'OPTC']] as [number, string][], reply: [m(21, '{2}', 53, 0, 0.3, 0.5, 2.5, -1, 0.05, 0.12, -0.03, 150)] })),
  { msgId: '54', when: [[4, 'NOCALC']], reply: [error(2, 200, 'No security definition has been found')] },
  // REQ_SEC_DEF_OPT_PARAMS: [78, reqId, symbol, futFopExchange, secType, conId].
  { msgId: '78', reply: [m(75, '{1}', 'SMART', '{5}', 'AAPL', '100', 2, '20260220', '20260116', 3, 200, 150, 175), m(76, '{1}')] },
  { msgId: '91', reply: [m(93, '{1}', 2, 0, 0.0001, 1, 0.01)] },
  { msgId: '83', reply: [m(82, '{1}', 2, 0, 'NYSE', 'N', 1, 'ARCA', 'P')] },
]

/** Account, orders and connection. */
// prettier-ignore
const ACCOUNT_RULES: Rule[] = [
  // VERIFY_REQUEST [65, 1, apiName, apiVersion] and VERIFY_MESSAGE [66, 1, apiData].
  { msgId: '65', reply: [m(65, 1, 'challenge:{2}')] },
  { msgId: '66', when: [[2, 'signed:challenge:ibkit-test']], reply: [m(66, 1, 'true', '')] },
  { msgId: '66', reply: [m(66, 1, 'false', 'the signature is not valid')] },
  // VERIFY_AND_AUTH_REQUEST [72, 1, apiName, apiVersion, key] and _MESSAGE [73, 1, apiData, xyzResponse].
  { msgId: '72', reply: [m(69, 1, 'challenge:{4}', 'xyz')] },
  { msgId: '73', when: [[3, 'xyz-answer']], reply: [m(70, 1, 'true', '')] },
  { msgId: '73', reply: [m(70, 1, 'false', 'the xyz answer is not valid')] },
  // REQ_ACCOUNT_SUMMARY [62, 1, reqId, group, tags].
  { msgId: '62', when: [[3, 'NoSuchGroup']], reply: [error(2, 321, "Error validating request.-'bA' : cause - Invalid account group")] },
  { msgId: '62', reply: [m(63, 1, '{2}', ACCOUNT, 'NetLiquidation', '100000', 'USD'), m(64, 1, '{2}')] },
  // REQ_ACCOUNT_DATA [6, 2, subscribe, account].
  { msgId: '6', when: [[3, PORTFOLIO_ACCOUNT], [2, '1']], reply: [
    m(6, 2, 'NetLiquidation', '250000.5', 'USD', PORTFOLIO_ACCOUNT),
    m(6, 2, 'AccountType', 'INDIVIDUAL', '', PORTFOLIO_ACCOUNT),
    m(7, 8, 8314, 'IBM', 'STK', '', 0, '', '', 'NYSE', 'USD', 'IBM', 'IBM', 10, 125.5, 1255, 120.5, 50, MAX, PORTFOLIO_ACCOUNT),
    m(54, 1, PORTFOLIO_ACCOUNT),
  ] },
  { msgId: '6', when: [[3, PORTFOLIO_ACCOUNT]], reply: [] },
  { msgId: '6', reply: [m(6, 2, 'NetLiquidation', '100000', 'USD', ACCOUNT), m(54, 1, ACCOUNT)] },
  // REQ_ACCOUNT_UPDATES_MULTI [76, 1, reqId, account, modelCode, ledgerAndNlv].
  { msgId: '76', reply: [m(73, 1, '{2}', ACCOUNT, '', 'CashBalance', '5000', 'USD'), m(74, 1, '{2}')] },
  { msgId: '61', reply: [m(61, 3, ACCOUNT, 8314, 'IBM', 'STK', '', 0, '', '', 'NYSE', 'USD', 'IBM', 'IBM', 10, 120.5), m(62, 1)] },
  // REQ_POSITIONS_MULTI [74, 1, reqId, account, modelCode].
  { msgId: '74', reply: [m(71, 1, '{2}', ACCOUNT, 8314, 'IBM', 'STK', '', 0, '', '', 'NYSE', 'USD', 'IBM', 'IBM', 10, 120.5, '{4}'), m(72, 1, '{2}')] },
  // REQ_PNL [92, reqId, account, modelCode].
  { msgId: '92', when: [[3, 'PARTIAL']], reply: [m(94, '{1}', 10.5, MAX, MAX)] },
  { msgId: '92', when: [[3, 'REFUSED']], reply: [error(1, 321, "Error validating request.-'bA' : cause - Invalid model code")] },
  { msgId: '92', reply: [m(94, '{1}', 10.5, 20.5, 30.5)] },
  // REQ_PNL_SINGLE [94, reqId, account, modelCode, conId].
  { msgId: '94', reply: [m(95, '{1}', 10, 1.5, 2.5, MAX, 1255)] },
  // REQ_EXECUTIONS [7, 3, reqId, clientId, account, time, symbol, ...]: an
  // opening fill without realized P&L and a closing one with it.
  { msgId: '7', when: [[6, 'EXEC']], reply: [
    execution('x1', 'BOT'), m(59, 1, 'x1', 1.0, 'USD', MAX, MAX, ''),
    execution('x2', 'SLD'), m(59, 1, 'x2', 1.0, 'USD', 12.5, MAX, ''),
    m(55, 1, '{2}'),
  ] },
  { msgId: '7', reply: [m(55, 1, '{2}')] },
  // REQ_COMPLETED_ORDERS [99, apiOnly].
  { msgId: '99', when: [[1, '1']], reply: [COMPLETED_ORDER, m(102)] },
  { msgId: '99', reply: [m(102)] },
  { msgId: '16', reply: [OTHER_CLIENT_ORDER, m(53, 1)] },
  { msgId: '5', reply: [m(53, 1)] },
  { msgId: '79', reply: [m(77, '{1}', 1, 'TierA', '1', 'Tier A')] },
  { msgId: '80', reply: [m(78, 1, ACCOUNT, 'F1')] },
  { msgId: '104', reply: [m(107, '{1}', 'brand-1')] },
  { msgId: '49', reply: [m(49, 1, 1767225600)] },
  { msgId: '105', reply: [m(109, 1767225600123)] },
]

/** Contract details and orders. */
// prettier-ignore
const ORDER_RULES: Rule[] = [
  // REQ_CONTRACT_DATA: [9, 8, reqId, conId, symbol, ...].
  { msgId: '9', when: [[4, 'XYZ']], reply: [error(2, 200, 'No security definition has been found for the request')] },
  // AMB matches two listings: the second has conId 265599.
  { msgId: '9', when: [[4, 'AMB']], reply: [[...m(10, '{2}'), ...CONTRACT_AAPL], [...m(10, '{2}'), ...CONTRACT_AAPL.map((f) => (f === '265598' ? '265599' : f))], m(52, 1, '{2}')] },
  { msgId: '9', reply: [[...m(10, '{2}'), ...CONTRACT_AAPL], m(52, 1, '{2}')] },
  // REQ_MATCHING_SYMBOLS [81, reqId, pattern].
  { msgId: '81', reply: [m(79, '{1}', 1, 265598, 'AAPL', 'STK', 'NASDAQ', 'USD', 2, 'OPT', 'WAR', 'APPLE INC', '')] },
  // PLACE_ORDER: [3, orderId, conId, symbol, ...].
  { msgId: '3', when: [[3, 'REJ']], reply: [error(1, 201, 'Order rejected - reason: no trading permissions')] },
  { msgId: '3', when: [[3, 'NOMARGIN']], reply: [error(1, 201, 'Order rejected - reason: insufficient margin')] },
  { msgId: '3', when: [[3, 'WHATIF']], reply: [openOrder('PreSubmitted', 'WHATIF', true, '2500.5')] },
  // MOD answers with a status only, so the order is the one the client sent.
  { msgId: '3', when: [[3, 'MOD']], reply: [orderStatus('{1}', 'Submitted', 0, 100, 0)] },
  { msgId: '3', when: [[3, 'MSFT']], reply: [openOrder('Submitted', 'MSFT'), orderStatus('{1}', 'Submitted', 0, 100, 0)] },
  { msgId: '3', reply: FILLED_ORDER },
  // CANCEL_ORDER: [4, 1, orderId, manualCancelTime].
  { msgId: '4', reply: [orderStatus('{2}', 'Cancelled', 0, 100, 0)] },
]

/** Advisor, scanner, news, WSH and display groups. */
// prettier-ignore
const SERVICE_RULES: Rule[] = [
  // REQUEST_FA [18, 1, faDataType] and REPLACE_FA [19, 1, faDataType, xml, reqId].
  { msgId: '18', reply: [m(16, 1, '{2}', '<ListOfGroups/>')] },
  { msgId: '19', when: [[3, 'BAD']], reply: [error(4, 10229, 'The FA configuration XML is not valid')] },
  { msgId: '19', reply: [m(103, '{4}', 'Groups replaced')] },
  { msgId: '24', reply: [m(19, 1, '<ScanParameterResponse/>')] },
  // REQ_SCANNER_SUBSCRIPTION [22, reqId, rows, instrument, location, scanCode, ...].
  { msgId: '22', when: [[5, 'BAD']], reply: [error(1, 162, 'Historical Market Data Service error message:Scanner filter is invalid')] },
  { msgId: '22', reply: [m(20, 3, '{1}', 1, 0, 265598, 'AAPL', 'STK', '', 0, '', 'SMART', 'USD', 'AAPL', 'NMS', 'NMS', '', '', '', '')] },
  { msgId: '85', reply: [m(85, 2, 'BRFG', 'Briefing.com General Market Columns', 'BZ', 'Benzinga Pro')] },
  // REQ_NEWS_ARTICLE [84, reqId, provider, articleId, options].
  { msgId: '84', when: [[3, 'PDF']], reply: [m(83, '{1}', 1, 'JVBERi0xLjQ=')] },
  { msgId: '84', when: [[3, 'MISSING']], reply: [error(1, 10172, 'Failed to request news article')] },
  { msgId: '84', reply: [m(83, '{1}', 0, '<p>Apple beats</p>')] },
  // REQ_HISTORICAL_NEWS [86, reqId, conId, providers, start, end, max, options].
  { msgId: '86', when: [[2, '1']], reply: [error(1, 10276, 'News feed is not allowed')] },
  { msgId: '86', reply: [
    m(86, '{1}', '2026-01-02 15:04:05.0', 'BRFG', 'BRFG$1', 'Apple beats'),
    m(86, '{1}', '2026-01-01 09:30:00.0', 'BZ', 'BZ$2', 'Apple opens'),
    m(87, '{1}', 0),
  ] },
  { msgId: '12', reply: [m(14, 1, 7, 2, 'Trading on NYSE is halted', 'NYSE'), m(14, 1, 8, 3, 'Trading on NYSE resumed', 'NYSE')] },
  { msgId: '100', reply: [m(104, '{1}', '{"event_types":[]}')] },
  // REQ_WSH_EVENT_DATA [102, reqId, conId, filter, watchlist, portfolio, competitors, start, end, limit].
  { msgId: '102', when: [[2, '1']], reply: [error(1, 10276, 'WSH is not allowed')] },
  { msgId: '102', reply: [m(105, '{1}', '[{"event_type":"wshe_ed"},{"event_type":"wshe_div"}]')] },
  // QUERY_DISPLAY_GROUPS [67, 1, reqId] and SUBSCRIBE_TO_GROUP_EVENTS [68, 1, reqId, groupId].
  { msgId: '67', reply: [m(67, 1, '{2}', '4|1|2')] },
  { msgId: '68', when: [[3, '9']], reply: [error(2, 10175, 'Invalid display group')] },
  { msgId: '68', reply: [m(68, 1, '{2}', '8314@SMART')] },
  // UPDATE_DISPLAY_GROUP [69, 1, reqId, contractInfo]: TWS echoes the new contract.
  { msgId: '69', reply: [m(68, 1, '{2}', '{3}')] },
]

export const RULES: Rule[] = [...MARKET_RULES, ...ACCOUNT_RULES, ...ORDER_RULES, ...SERVICE_RULES]

/** A fake TWS with every rule at `serverVersion`, and a connected client. */
export async function start(
  serverVersion = 178,
  options: { requestTimeout?: number; clientId?: number } = {},
) {
  const tws = await native.fakeTws({
    serverVersion,
    nextValidId: 1000,
    accounts: ACCOUNT,
    rules: RULES,
  })
  const ib = await connect({
    port: tws.port,
    clientId: options.clientId ?? 1,
    requestTimeout: options.requestTimeout ?? 5,
  })
  return { tws, ib }
}

/** The shared fake TWS and client of a test file: fresh for each test. */
export function useTws(): {
  tws: FakeTwsCore
  ib: Client
  requests: (msgId: string) => string[][]
} {
  const state = {} as { tws: FakeTwsCore; ib: Client; requests: (msgId: string) => string[][] }
  beforeEach(async () => {
    Object.assign(state, await start())
    state.requests = (msgId) => state.tws.requests().filter((fields) => fields[0] === msgId)
  })
  afterEach(async () => {
    await state.ib.close()
    state.tws.close()
  })
  return state
}

/** Wait until `condition` holds. */
export async function until(condition: () => boolean, timeoutMs = 5000): Promise<void> {
  const deadline = Date.now() + timeoutMs
  while (!condition()) {
    if (Date.now() > deadline) throw new Error("condition not reached")
    await Bun.sleep(10)
  }
}

/** The first item of `stream`, without closing it. */
export async function first<T>(stream: AsyncIterable<T>): Promise<T> {
  const iterator = stream[Symbol.asyncIterator]()
  const item = await iterator.next()
  if (item.done) throw new Error("the stream ended")
  return item.value
}
