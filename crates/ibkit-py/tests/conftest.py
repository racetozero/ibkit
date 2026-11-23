"""Shared fixtures: a fake TWS server (the Rust one) with scripted answers.

The answers are TWS messages at server version 178. Request fields are
indexed as the encoder writes them (message id first).
"""

from __future__ import annotations

import time
from collections.abc import Callable, Iterator
from dataclasses import dataclass

import pytest
from ibkit import _ibkit

MAX = '1.7976931348623157e308'
ACCOUNT = 'DU123456'


def m(*fields: object) -> list[str]:
    return [str(f) for f in fields]


# fmt: off
def open_order(order_id: object, perm_id: int, status: str, symbol: str = 'AAPL', what_if: bool = False, margin: str = '') -> list[str]:
    f = m(5, order_id, 265598, symbol, 'STK', '', 0, '', '', 'SMART', 'USD', symbol, 'NMS', 'BUY', 100, 'LMT', 150, '', 'DAY', '', ACCOUNT, 'O', 0, '', 1, perm_id, 0, 0, 0, '', '')
    f += m('', '', '', '', '', '', '', '', 0, '', -1)
    f += m(0, '', '', '', '', '', 0, 0, 0, 0, '', 0, 0, 0, '', 0, 0)
    f += m('', 0, '', '', 0, 0, '', '', '', '', '', 0, 0, 0, '', '', '', '', 0, '', '', 0, 0, '')
    f += m(0, int(what_if), status, '', '', '', margin, '', '', '', '', '', 1.5, '', '', 'USD', '')
    f += m(0, 0, 0, '', MAX, MAX, MAX, MAX, MAX, MAX, 0, '', '', '', MAX, 0, 0, 0, 0, '', '', 0, '', '', '', '', '')
    return f


def order_status(order_id: object, status: str, filled: float, remaining: float, avg: float) -> list[str]:
    return m(3, order_id, status, filled, remaining, avg, 777, 0, avg, 1, '', 0)


CONTRACT_AAPL = ['AAPL', 'STK', '', 0, '', 'SMART', 'USD', 'AAPL', 'NMS', 'NMS', 265598, 0.01, 1, 'LMT', 'SMART,NASDAQ', 1, 0, 'APPLE INC', 'NASDAQ', '', 'Technology', '', '', 'US/Eastern', '', '', '', '', 0, 1, 'AAPL', '', '26', '', 'COMMON', 0.0001, 0.0001, 100]
BARS = [2, '20260102', 1, 2, 0.5, 1.5, 100, 1.2, 10, '20260105', 1.5, 2.5, 1, 2, 200, 1.8, 20]


def place_order(req: list[str]) -> list[list[str]]:
    oid, symbol = req[1], req[3]
    if symbol == 'MSFT':
        return [open_order(oid, 778, 'Submitted', 'MSFT'), order_status(oid, 'Submitted', 0, 100, 0)]
    if symbol == 'REJ':
        return [m(4, 2, oid, 201, 'Order rejected', '')]
    if symbol == 'WHATIF':
        return [open_order(oid, 779, 'PreSubmitted', 'WHATIF', True, '2500.5')]
    if symbol == 'HOLD':  # no answer: the test sends the messages
        return []
    if symbol == 'HELD':
        return [open_order(oid, 780, 'PreSubmitted', 'HELD'), m(3, oid, 'PreSubmitted', 0, 100, 0, 780, 0, 0, 1, 'locate', 0)]
    if symbol == 'NOACCT':  # 321 while PendingSubmit rejects the order
        return [m(4, 2, oid, 321, "Error validating request.-'bW' : cause - The account code is required for this operation", '{"rejectReason":"account"}')]
    return [
        open_order(oid, 777, 'Submitted'),
        order_status(oid, 'Submitted', 0, 100, 0),
        m(11, -1, oid, 265598, 'AAPL', 'STK', '', 0, '', '', 'ISLAND', 'USD', 'AAPL', 'NMS', 'e1', '20260102 10:00:00', ACCOUNT, 'ISLAND', 'BOT', 100, 150, 777, 1, 0, 100, 150, '', '', '', '', 1, 0),
        order_status(oid, 'Filled', 100, 0, 150),
        m(59, 1, 'e1', 1.0, 'USD', MAX, MAX, ''),
    ]


def responder(req: list[str]) -> list[list[str]]:
    msg_id = int(req[0])
    if msg_id == 61:
        return [m(61, 3, ACCOUNT, 8314, 'IBM', 'STK', '', 0, '', '', 'NYSE', 'USD', 'IBM', 'IBM', 10, 120.5), m(62, 1)]
    if msg_id == 5:
        return [m(53, 1)]
    if msg_id == 99:
        return [m(102)]
    if msg_id == 6:
        return [m(6, 2, 'NetLiquidation', '100000', 'USD', ACCOUNT), m(54, 1, ACCOUNT)]
    if msg_id == 76:
        return [m(74, 1, req[2])]
    if msg_id == 7:
        return [m(55, 1, req[2])]
    if msg_id == 9:
        if req[4] == 'XYZ':
            return [m(4, 2, req[2], 200, 'No security definition has been found for the request', '')]
        out = [m(10, req[2], *CONTRACT_AAPL)]
        if req[4] == 'AMB':  # two listings; the second has conId 265599
            out.append([f if f != '265598' else '265599' for f in out[0]])
        return [*out, m(52, 1, req[2])]
    if msg_id == 3:
        return place_order(req)
    if msg_id == 4:  # CANCEL_ORDER at 178: [4, 1, orderId, manualCancelTime]
        return [order_status(req[2], 'Cancelled', 0, 100, 0)]
    if msg_id == 20:  # keepUpToDate is the second-to-last field
        out = [m(17, req[1], 'a', 'b', *BARS)]
        if req[-2] == '1':
            out.append(m(90, req[1], 1, '20260106', 2.2, 2.3, 2.4, 2.1, 2.25, 10))
        return out
    if msg_id == 10:
        r = req[2]
        return [m(13, 1, r, 0, 'NSDQ', 0, 1, 150.25, 300, 0), m(13, 1, r, 0, 'NSDQ', 0, 0, 150.5, 200, 0)]
    if msg_id == 1:  # snapshot flag at index 17
        r = req[2]
        if req[4] == 'HOLD':
            return []
        if req[4] == 'NOPERM':
            return [m(4, 2, r, 354, 'Requested market data is not subscribed.', '')]
        out = [m(1, 6, r, 1, 150.25, 300, 1), m(1, 6, r, 2, 150.5, 200, 1), m(1, 6, r, 4, 150.4, 5, 0), m(2, 6, r, 8, 12345)]
        if req[17] == '1':
            out.append(m(57, 1, r))
        return out
    if msg_id == 49:
        return [m(49, 1, 1767225600)]
    if msg_id == 100:
        return [m(104, req[1], '{"meta":1}')]
    if msg_id == 102:
        return [m(105, req[1], '{"event":' + req[2] + '}')]
    return []
# fmt: on


@pytest.fixture
def tws():
    server = _ibkit.FakeTws(178, 1000, ACCOUNT, responder)
    yield server
    server.close()


# ---- answers of the ibkit.connect API (as crates/ibkit/tests/support/mod.rs) ----

#: The account whose updates include a portfolio.
PORTFOLIO_ACCOUNT = 'DU777'
_busted: set[str] = set()


# fmt: off
def completed_order(completed_time: str) -> list[str]:
    f = m(101, 265598, 'AAPL', 'STK', '', 0, '', '', 'SMART', 'USD', 'AAPL', 'NMS', 'BUY', 100, 'LMT', 150.5, '', 'DAY', '', ACCOUNT, 'O', 0, 'ref', 1234567890, 0, 0, 0, '')
    f += m('', '', '', '', '', '', '', '', 0, '', -1)
    f += m('', '', '', '', '', '', 0, 0, '', 0, 0)
    f += m('', 0, '', '', 0, 0, '', '')
    f += m('', 0, 0, 0, '', '', '', '')
    f += m('', '', 0, 0, '', 0, 'Filled', 0, 0, 0)
    f += m('', '', '', 0, 0, '', 100, 0, 0, '', 0, 0, 0, completed_time, 'Filled Size: 100')
    f += m('', '', '', '', '')
    return f


def execution(req_id: str, exec_id: str, side: str, shares: float) -> list[str]:
    return m(11, req_id, 0, 265598, 'AAPL', 'STK', '', 0, '', '', 'ISLAND', 'USD', 'AAPL', 'NMS', exec_id, '20260102 10:00:00', ACCOUNT, 'ISLAND', side, shares, 150, 778, 1, 0, shares, 150, '', '', '', '', 1, 0)


def _error(req_id: str, code: int, message: str) -> list[str]:
    return m(4, 2, req_id, code, message, '')


def _account_and_services(req: list[str]) -> list[list[str]] | None:
    def at(i: int) -> str:
        return req[i] if i < len(req) else ''

    match int(req[0]), at(1), at(2), at(3):
        # VERIFY_REQUEST [65, 1, apiName, apiVersion] and VERIFY_MESSAGE [66, 1, apiData].
        case 65, *_:
            return [m(65, 1, f'challenge:{at(2)}')]
        case 66, _, 'signed:challenge:ibkit-test', _:
            return [m(66, 1, 'true', '')]
        case 66, *_:
            return [m(66, 1, 'false', 'the signature is not valid')]
        # VERIFY_AND_AUTH_REQUEST [72, 1, apiName, apiVersion, key] and _MESSAGE [73, 1, apiData, xyz].
        case 72, *_:
            return [m(69, 1, f'challenge:{at(4)}', 'xyz')]
        case 73, _, _, 'xyz-answer':
            return [m(70, 1, 'true', '')]
        case 73, *_:
            return [m(70, 1, 'false', 'the xyz answer is not valid')]
        # REQ_ACCOUNT_SUMMARY [62, 1, reqId, group, tags].
        case 62, _, r, 'NoSuchGroup':
            return [_error(r, 321, "Error validating request.-'bA' : cause - Invalid account group")]
        # A summary that changes after its end.
        case 62, _, r, 'LIVE':
            return [m(63, 1, r, ACCOUNT, 'NetLiquidation', '100000', 'USD'), m(64, 1, r), m(63, 1, r, ACCOUNT, 'NetLiquidation', '100250.5', 'USD')]
        case 62, _, r, _:
            return [m(63, 1, r, ACCOUNT, 'NetLiquidation', '100000', 'USD'), m(64, 1, r)]
        # REQ_AUTO_OPEN_ORDERS [15, 1, bind]: TWS binds a manual order.
        case 15, _, '1', _:
            return [m(100, 1234567890, 0, -5)]
        # REQ_ACCOUNT_DATA [6, 2, subscribe, account].
        case 6, _, '1', a if a == PORTFOLIO_ACCOUNT:
            return [
                m(6, 2, 'NetLiquidation', '250000.5', 'USD', a),
                m(6, 2, 'AccountType', 'INDIVIDUAL', '', a),
                m(7, 8, 8314, 'IBM', 'STK', '', 0, '', '', 'NYSE', 'USD', 'IBM', 'IBM', 10, 125.5, 1255, 120.5, 50, MAX, a),
                m(54, 1, a),
                m(8, 1, '15:30'),
            ]
        case 6, _, _, a if a == PORTFOLIO_ACCOUNT:
            return []
        # REQ_ACCOUNT_UPDATES_MULTI [76, 1, reqId, account, modelCode, ledger].
        case 76, _, r, _:
            return [m(73, 1, r, ACCOUNT, '', 'CashBalance', '5000', 'USD'), m(74, 1, r)]
        # REQ_POSITIONS_MULTI [74, 1, reqId, account, modelCode].
        case 74, _, r, _:
            return [m(71, 1, r, ACCOUNT, 8314, 'IBM', 'STK', '', 0, '', '', 'NYSE', 'USD', 'IBM', 'IBM', 10, 120.5, at(4)), m(72, 1, r)]
        # REQ_PNL [92, reqId, account, modelCode].
        case 92, r, _, 'PARTIAL':
            return [m(94, r, 10.5, MAX, MAX)]
        case 92, r, _, 'REFUSED':
            return [_error(r, 321, "Error validating request.-'bA' : cause - Invalid model code")]
        case 92, r, _, _:
            return [m(94, r, 10.5, 20.5, 30.5)]
        # REQ_PNL_SINGLE [94, reqId, account, modelCode, conId].
        case 94, r, *_:
            return [m(95, r, 10, 1.5, 2.5, MAX, 1255)]
        # REQ_EXECUTIONS [7, 3, reqId, clientId, account, time, symbol, ...].
        case 7, _, r, _ if at(6) == 'EXEC':
            return [
                execution(r, 'x1', 'BOT', 100), m(59, 1, 'x1', 1.0, 'USD', MAX, MAX, ''),
                execution(r, 'x2', 'SLD', 100), m(59, 1, 'x2', 1.0, 'USD', 12.5, MAX, ''),
                m(55, 1, r),
            ]
        # REQ_COMPLETED_ORDERS [99, apiOnly].
        case 99, '1', *_:
            return [completed_order('20260102 10:00:00 America/New_York'), m(102)]
        # REQ_ALL_OPEN_ORDERS: an order of client id 7.
        case 16, *_:
            other = open_order(2001, 888, 'Submitted', 'OTHER')
            other[24] = '7'  # clientId
            return [other, m(53, 1)]
        # PLACE_ORDER of a what-if order that TWS refuses.
        case 3, oid, _, 'NOMARGIN':
            return [_error(oid, 201, 'Order rejected - reason: insufficient margin')]
        case 79, r, *_:
            return [m(77, r, 1, 'TierA', '1', 'Tier A')]
        # REQ_MATCHING_SYMBOLS [81, reqId, pattern]: SYMBOL_SAMPLES.
        case 81, r, *_:
            return [m(79, r, 1, 265598, 'AAPL', 'STK', 'NASDAQ', 'USD', 2, 'OPT', 'WAR', 'APPLE INC', '')]
        case 80, *_:
            return [m(78, 1, ACCOUNT, 'F1')]
        case 104, r, *_:
            return [m(107, r, 'brand-1')]
        case 105, *_:
            return [m(109, 1767225600123)]
        # REQUEST_FA [18, 1, faDataType] and REPLACE_FA [19, 1, faDataType, xml, reqId].
        case 18, _, kind, _:
            return [m(16, 1, kind, '<ListOfGroups/>')]
        case 19, _, _, 'BAD':
            return [_error(at(4), 10229, 'The FA configuration XML is not valid')]
        case 19, *_:
            return [m(103, at(4), 'Groups replaced')]
        case 24, *_:
            return [m(19, 1, '<ScanParameterResponse/>')]
        # REQ_SCANNER_SUBSCRIPTION [22, reqId, rows, instrument, location, scanCode, ...].
        case 22, r, *_ if at(5) == 'BAD':
            return [_error(r, 162, 'Historical Market Data Service error message:Scanner filter is invalid')]
        case 22, r, *_:
            return [m(20, 3, r, 1, 0, 265598, 'AAPL', 'STK', '', 0, '', 'SMART', 'USD', 'AAPL', 'NMS', 'NMS', '', '', '', '')]
        case 85, *_:
            return [m(85, 2, 'BRFG', 'Briefing.com General Market Columns', 'BZ', 'Benzinga Pro')]
        # REQ_NEWS_ARTICLE [84, reqId, provider, articleId, options].
        case 84, r, _, 'PDF':
            return [m(83, r, 1, 'JVBERi0xLjQ=')]
        case 84, r, _, 'MISSING':
            return [_error(r, 10172, 'Failed to request news article')]
        case 84, r, *_:
            return [m(83, r, 0, '<p>Apple beats</p>')]
        # REQ_HISTORICAL_NEWS [86, reqId, conId, providers, start, end, max, options].
        case 86, r, '1', _:
            return [_error(r, 10276, 'News feed is not allowed')]
        case 86, r, *_:
            return [
                m(86, r, '2026-01-02 15:04:05.0', 'BRFG', 'BRFG$1', 'Apple beats'),
                m(86, r, '2026-01-01 09:30:00.0', 'BZ', 'BZ$2', 'Apple opens'),
                m(87, r, 0),
            ]
        case 12, *_:
            return [m(14, 1, 7, 2, 'Trading on NYSE is halted', 'NYSE'), m(14, 1, 8, 3, 'Trading on NYSE resumed', 'NYSE')]
        # REQ_WSH_EVENT_DATA [102, reqId, conId, filter, ...].
        case 102, r, '1', _:
            return [_error(r, 10276, 'WSH is not allowed')]
        case 102, r, *_:
            return [m(105, r, '[{"event_type":"wshe_ed"},{"event_type":"wshe_div"}]')]
        # QUERY_DISPLAY_GROUPS [67, 1, reqId], SUBSCRIBE_TO_GROUP_EVENTS [68, 1, reqId, groupId]
        # and UPDATE_DISPLAY_GROUP [69, 1, reqId, contractInfo]: TWS echoes the new contract.
        case 67, _, r, _:
            return [m(67, 1, r, '4|1|2')]
        case 68, _, r, '9':
            return [_error(r, 10175, 'Invalid display group')]
        case 68, _, r, _:
            return [m(68, 1, r, '8314@SMART')]
        case 69, _, r, info:
            return [m(68, 1, r, info)]
    return None


def _market(req: list[str]) -> list[list[str]] | None:
    def at(i: int) -> str:
        return req[i] if i < len(req) else ''

    # Requests with a version field have the symbol at 4, others at 3.
    match int(req[0]), at(3), at(4):
        case 1, _, 'OPTQ':
            r = at(2)
            out = [
                m(1, 6, r, 1, 2.4, 10, 1), m(1, 6, r, 2, 2.6, 12, 1),
                m(21, r, 10, 0, 0.29, 0.49, 2.4, 0, 0.05, 0.1, -0.02, 150),
                m(21, r, 11, 0, 0.31, 0.51, 2.6, 0, 0.05, 0.1, -0.02, 150),
                m(21, r, 13, 0, 0.3, 0.5, 2.5, 0.1, 0.05, 0.12, -0.03, 150),
                m(81, r, 0.01, 'a6', 3),
            ]
            return [*out, m(57, 1, r)] if at(17) == '1' else out
        case 1, _, 'GENT':
            r = at(2)
            return [
                m(1, 6, r, 1, 150.25, 300, 1), m(2, 6, r, 29, 1000), m(2, 6, r, 30, 800),
                m(2, 6, r, 89, 50000), m(45, 6, r, 23, 0.25), m(45, 6, r, 24, 0.3),
                m(45, 6, r, 54, 12000), m(1, 6, r, 37, 150.3, 0, 0),
            ]
        # REQ_MKT_DEPTH: inserts and a delete move the rows below them.
        case 10, _, 'BOOK':
            r = at(2)
            return [
                m(13, 1, r, 0, 'NSDQ', 0, 1, 150.2, 100, 1), m(13, 1, r, 0, 'ARCA', 0, 1, 150.25, 300, 1),
                m(13, 1, r, 0, 'NSDQ', 0, 0, 150.5, 200, 1), m(13, 1, r, 1, 'IEX', 0, 1, 150.22, 50, 1),
                m(13, 1, r, 0, '', 2, 1, 150.25, 0, 1), m(13, 1, r, 1, 'NSDQ', 1, 1, 150.21, 150, 1),
            ]
        # REQ_MKT_DATA: ticks of every kind for the typed Quote fields, as
        # delayed data.
        case 1, _, 'TICKS':
            r = at(2)
            out = [
                m(58, 1, r, 3), m(81, r, 0.01, 'a6', 3), m(1, 6, r, 66, 150.25, 300, 1),
                m(1, 6, r, 72, 151.5, 0, 0), m(1, 6, r, 15, 120.5, 0, 0), m(2, 6, r, 63, 500),
                m(45, 6, r, 49, 0), m(45, 6, r, 31, -1.5), m(45, 6, r, 46, 3), m(45, 6, r, 101, 21.5),
                m(46, 6, r, 32, 'Q'), m(46, 6, r, 84, 'N'), m(46, 6, r, 45, '1767225600'),
                m(46, 6, r, 48, '150.5;100;1767225600123;12345;150.4;true'),
                m(46, 6, r, 59, '0.83,0.92,20260219,0.23'),
                m(46, 6, r, 47, 'PEEXCLXOR=25.5;NPRICE=-99999.99;'),
                m(47, 6, r, 38, -0.05, '-5.0', 151.2, 30, '20260320', 0.1, 0.5),
            ]
            return [*out, m(57, 1, r)] if at(17) == '1' else out
        # REQ_MKT_DATA and REQ_MKT_DEPTH of a CFD: TWS points to the underlying.
        case 1, _, 'CFD':
            return [m(91, at(2), 12087792, 'SMART')]
        case 10, _, 'CFD':
            return [m(92, at(2), 12087792, 'SMART')]
        # REQ_MKT_DATA for news headlines.
        case 1, _, 'NEWSFEED':
            return [m(84, at(2), 1767225600000, 'BRFG', 'BRFG$1', 'Apple beats', 'A:800015:L:en')]
        # REQ_TICK_BY_TICK_DATA with history: the last trades, then a live one.
        case 97, 'HIST', _:
            r = at(1)
            return [m(98, r, 2, 1767225500, 0, 150.1, 10, 'ISLAND', '', 1767225501, 2, 150.2, 20, 'ARCA', '', 1), m(99, r, 1, 1767225600, 150.5, 100, 0, 'ISLAND', '')]
        case 10, _, 'NODEPTH':
            return [_error(at(2), 309, 'Max number (3) of market depth requests has been reached')]
        case 82, *_:
            return [m(80, 2, 'ISLAND', 'STK', '', 'Deep2', 1, 'ARCA', 'STK', 'NYSE', 'Deep', '')]
        # REQ_TICK_BY_TICK_DATA [97, reqId, conId, symbol, ...].
        case 97, 'NOTICKS', _:
            return [_error(at(1), 10190, 'Max number of tick-by-tick requests has been reached.')]
        case 97, *_:
            r = at(1)
            return [m(99, r, 2, 1767225600, 150.5, 100, 2, 'ISLAND', ''), m(99, r, 3, 1767225601, 150.4, 150.6, 10, 20, 0), m(99, r, 4, 1767225602, 150.5)]
        # REQ_REAL_TIME_BARS [50, 3, reqId, conId, symbol, ...].
        case 50, _, 'MIDBARS':
            return [m(50, 3, at(2), 1767225605, 150.1, 150.3, 150.0, 150.2, -1, -1, -1)]
        case 50, _, 'BUST' if 'bars' not in _busted:
            _busted.add('bars')
            return [_error(at(2), 10225, 'Bust event occurred, current subscription is deactivated. Please resubscribe real-time bars immediately.')]
        case 50, _, 'BUST':
            return [m(50, 3, at(2), 1767225610, 1, 2, 0.5, 1.5, 100, 1.2, 10)]
        case 50, *_:
            return [m(50, 3, at(2), 1767225600, 1, 2, 0.5, 1.5, 100, 1.2, 10)]
        # REQ_HISTORICAL_DATA [20, reqId, conId, symbol, ...].
        case 20, 'INTRA', _:
            return [m(17, at(1), 's', 'e', 2, 1767225600, 150.1, 150.3, 150.0, 150.2, -1, -1, -1, 1767229200, 150.2, 150.6, 150.1, 150.5, 1000, 150.4, 12)]
        case 20, 'SCHED', _:
            return [m(106, at(1), '20260102-09:30:00', '20260105-16:00:00', 'US/Eastern', 2, '20260102-09:30:00', '20260102-16:00:00', '20260102', '20260105-09:30:00', '20260105-16:00:00', '20260105')]
        case 20, 'NOHIST', _:
            return [_error(at(1), 162, 'Historical Market Data Service error message:HMDS query returned no data')]
        case 87, 'EARLY', _:
            return [m(88, at(1), 345479400)]
        case 88, 'HISTO', _:
            return [m(89, at(1), 2, 150.0, 100, 150.5, 200)]
        # REQ_HISTORICAL_TICKS: the answer follows whatToShow (index 18).
        case 96, 'TICKS', _:
            r = at(1)
            match at(18):
                case 'TRADES':
                    return [m(98, r, 2, 1767225600, 0, 150.5, 100, 'ISLAND', '', 1767225601, 2, 150.6, 50, 'ARCA', 'I', 1)]
                case 'BID_ASK':
                    return [m(97, r, 1, 1767225600, 2, 150.4, 150.6, 10, 20, 1)]
            return [m(96, r, 1, 1767225600, 0, 150.5, 0, 1)]
        # REQ_CALC_IMPLIED_VOLAT and REQ_CALC_OPTION_PRICE.
        case 54 | 55, _, 'OPTC':
            return [m(21, at(2), 53, 0, 0.3, 0.5, 2.5, -1, 0.05, 0.12, -0.03, 150)]
        case 54, _, 'NOCALC':
            return [_error(at(2), 200, 'No security definition has been found')]
        # REQ_SEC_DEF_OPT_PARAMS [78, reqId, symbol, futFopExchange, secType, conId].
        case 78, *_:
            return [m(75, at(1), 'SMART', at(5), 'AAPL', '100', 2, '20260220', '20260116', 3, 200, 150, 175), m(76, at(1))]
        case 91, *_:
            return [m(93, at(1), 2, 0, 0.0001, 1, 0.01)]
        case 83, *_:
            return [m(82, at(1), 2, 0, 'NYSE', 'N', 1, 'ARCA', 'P')]
    return None
# fmt: on


def api_responder(req: list[str]) -> list[list[str]]:
    """``responder`` with the scenarios of the ibkit.connect API tests."""
    answer = _market(req)
    if answer is None:
        answer = _account_and_services(req)
    return responder(req) if answer is None else answer


@dataclass
class Fake:
    server: _ibkit.FakeTws
    requests: list[list[str]]

    def count(self, msg_id: str) -> int:
        return sum(1 for r in self.requests if r[0] == msg_id)

    def last(self, msg_id: str) -> list[str]:
        """The last request with message id ``msg_id``."""
        until(lambda: self.count(msg_id) > 0)
        return [r for r in self.requests if r[0] == msg_id][-1]


def fake_tws(
    server_version: int = 178,
    answer: Callable[[list[str]], list[list[str]]] = api_responder,
) -> Fake:
    requests: list[list[str]] = []

    def record(req: list[str]) -> list[list[str]]:
        requests.append(req)
        return answer(req)

    return Fake(_ibkit.FakeTws(server_version, 1000, ACCOUNT, record), requests)


@pytest.fixture
def fake() -> Iterator[Fake]:
    server = fake_tws()
    yield server
    server.server.close()


def until(condition: Callable[[], bool]) -> None:
    deadline = time.monotonic() + 5
    while not condition():
        assert time.monotonic() < deadline, 'the condition did not become true in 5 s'
        time.sleep(0.02)
