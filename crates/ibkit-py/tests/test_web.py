"""The hand-written flows of ibkit.web (sync and asyncio) against a local
HTTP and WebSocket server, as crates/ibkit-web/tests/api_flows.rs; the
table test of every method is test_web_table.py."""

from __future__ import annotations

import _thread
import asyncio
import base64
import dataclasses
import hashlib
import inspect
import json
import socket
import subprocess
import sys
import threading
import time
from collections.abc import Iterator
from pathlib import Path
from typing import Any

import ibkit.errors
import pytest
from ibkit import web
from ibkit.models import _layout, decode, wire
from ibkit.web import models
from web_support import TOKEN, Server, gateway, oauth2_config, private_key_pem

JSON = 'application/json'


@pytest.fixture
def server() -> Iterator[Server]:
    s = Server([(JSON, '{}')]).start()
    yield s
    s.stop()


def serve(*replies: tuple[str, str]) -> Server:
    return Server(list(replies)).start()


def order() -> models.SingleOrderSubmissionRequest:
    return models.SingleOrderSubmissionRequest(
        conid=265598,
        order_type='LMT',
        price=150.0,
        side=models.SingleOrderSubmissionRequestSide.BUY,
        tif='DAY',
        quantity=10.0,
        c_oid='my-1',
        outside_rth=True,
        manual_indicator=False,
        ext_operator='algo1',
    )


QUESTIONS = (
    (JSON, '[{"id":"q1","message":["Price exceeds the 3% constraint."]}]'),
    (JSON, '[{"id":"q2","message":["Are you sure?"],"messageIds":["o163"]}]'),
    (JSON, '[{"order_id":"1234","order_status":"Submitted"}]'),
)


def check_questions(s: Server, placed: list[models.OrderAnswer]) -> None:
    assert (placed[0].order_id, placed[0].order_status) == ('1234', 'Submitted')
    place = s.next()
    assert place.path == '/v1/api/iserver/account/DU1/orders'
    ticket = place.json()['orders'][0]
    assert (ticket['conid'], ticket['orderType'], ticket['cOID']) == (
        265598,
        'LMT',
        'my-1',
    )
    assert (ticket['outsideRTH'], ticket['manualIndicator'], ticket['side']) == (
        True,
        False,
        'BUY',
    )
    assert 'acctId' not in ticket, 'absent fields are left out'
    for qid in ('q1', 'q2'):
        reply = s.next()
        assert (reply.path, reply.json()) == (
            f'/v1/api/iserver/reply/{qid}',
            {'confirmed': True},
        )


def test_place_confirmed_answers_each_question() -> None:
    s = serve(*QUESTIONS)
    placed = gateway(s.root).orders.place_confirmed(
        'DU1', orders=[order()], max_replies=5
    )
    check_questions(s, placed)
    s.stop()


async def test_async_place_confirmed_answers_each_question() -> None:
    s = serve(*QUESTIONS)
    client = await web.connect_async(f'{s.root}/v1/api', pacing=False)
    placed = await client.orders.place_confirmed('DU1', orders=[order()], max_replies=5)
    check_questions(s, placed)
    s.stop()


def test_place_confirmed_stops_after_the_limit_and_reports_rejections() -> None:
    s = serve((JSON, '[{"id":"q1","message":["Confirm?"]}]'))
    with pytest.raises(
        ibkit.errors.InvalidArgumentError, match='after 2 replies.*suppress'
    ):
        gateway(s.root).orders.place_confirmed('DU1', orders=[order()], max_replies=2)
    s.stop()
    s = serve((JSON, '{"error":"Order rejected: no trading permissions"}'))
    with pytest.raises(web.WebOrderRejectedError) as info:
        gateway(s.root).orders.place_confirmed('DU1', orders=[order()], max_replies=2)
    assert 'no trading permissions' in info.value.reason
    s.stop()


def test_answers_decode_leniently_and_keep_unlisted_fields() -> None:
    s = serve(
        (
            JSON,
            '{"authenticated":"true","connected":1,"competing":false,"message":"","fail":"","newField":{"a":1}}',
        )
    )
    status = gateway(s.root).session.status()
    assert (status.authenticated, status.connected, status.competing) == (
        True,
        True,
        False,
    )
    assert status.message == '', "IBKR's values stay as they are"
    assert status.extra == {'newField': {'a': 1}}
    s.stop()


def test_an_answer_that_does_not_match_names_the_request_and_the_type() -> None:
    s = serve((JSON, '{"authenticated":"perhaps"}'))
    with pytest.raises(web.DecodeError) as info:
        gateway(s.root).session.status()
    e = info.value
    assert (e.method, e.url.endswith('/v1/api/iserver/auth/status')) == ('POST', True)
    assert 'BrokerageSessionStatus' in e.type_name and 'perhaps' in e.body
    assert 'raw request' in str(e)
    s.stop()


def test_an_http_error_has_the_status_and_the_body() -> None:
    s = Server([(JSON, '{"error":"not authenticated"}')], status=401).start()
    with pytest.raises(web.HttpStatusError) as info:
        gateway(s.root).accounts.list()
    assert (info.value.status, info.value.method) == (401, 'GET')
    assert 'not authenticated' in info.value.body
    s.stop()


def test_connect_with_oauth2_opens_the_brokerage_session_with_the_bearer_token() -> (
    None
):
    s = serve((JSON, TOKEN))
    client = web.connect(f'{s.root}/v1/api', oauth2=oauth2_config(s.root), pacing=False)
    assert client.live_session_token == 'acc-1'
    sso = s.next()
    assert (sso.path, sso.json()) == (
        '/gw/api/v1/sso-sessions',
        {'ip': '1.2.3.4', 'credential': 'user1'},
    )
    init = s.next()
    assert init.path == '/v1/api/iserver/auth/ssodh/init'
    assert init.headers['authorization'] == 'Bearer acc-1'
    assert init.json() == {'publish': True, 'compete': False}
    _ = client.account_management.status('U123')
    get = s.next()
    assert (get.path, get.headers['authorization']) == (
        '/gw/api/v1/accounts/U123/status',
        'Bearer acc-1',
    )
    s.stop()


def test_connect_with_oauth1_asks_for_the_live_session_token(tmp_path: Path) -> None:
    key = tmp_path / 'key.pem'
    key.write_text(private_key_pem())
    public = subprocess.run(
        ['openssl', 'rsa', '-in', str(key), '-pubout'], capture_output=True, check=True
    ).stdout
    (tmp_path / 'pub.pem').write_bytes(public)
    secret = subprocess.run(
        ['openssl', 'pkeyutl', '-encrypt', '-pubin', '-inkey', str(tmp_path / 'pub.pem')],
        input=b'0a1b2c3d', capture_output=True, check=True,
    ).stdout  # fmt: skip
    prime = 'ffffffffffffffffc90fdaa22168c234c4c6628b80dc1cd129024e088a67cc74020bbea63b139b22514a08798e3404ddef9519b3cd3a431b302b0a6df25f14374fe1356d6d51c245e485b576625e7ec6f44c42e9a63a3620ffffffffffffffff'
    oauth = web.OAuthConfig(
        'TESTCONS',
        'tok',
        base64.b64encode(secret).decode(),
        private_key_pem(),
        private_key_pem(),
        prime,
    )
    s = serve(
        (
            JSON,
            '{"diffie_hellman_response":"2","live_session_token_signature":"00","live_session_token_expiration":1}',
        )
    )
    with pytest.raises(ibkit.errors.IbkitError):
        web.connect(f'{s.root}/v1/api', oauth=oauth, pacing=False)
    lst = s.next()
    assert (lst.method, lst.path) == ('POST', '/v1/api/oauth/live_session_token')
    assert (
        lst.headers['authorization'].startswith('OAuth ')
        and 'TESTCONS' in lst.headers['authorization']
    )
    s.stop()


def test_files_come_back_as_bytes() -> None:
    # The token, the SSO session and the brokerage session, then the file.
    s = serve(
        (JSON, TOKEN), (JSON, TOKEN), (JSON, TOKEN), ('application/pdf', '%PDF-1.7')
    )
    client = web.connect(f'{s.root}/v1/api', oauth2=oauth2_config(s.root), pacing=False)
    doc = client.reports.statement(
        body=models.StmtRequest(
            account_id='U1', start_date='2026-01-01', end_date='2026-01-31'
        )
    )
    assert doc == web.WebFile('application/pdf', b'%PDF-1.7')
    s.stop()


def test_keep_alive_tickles_until_closed(server: Server) -> None:
    client = gateway(server.root)
    with pytest.raises(ibkit.errors.InvalidArgumentError, match='positive'):
        client.session.keep_alive(0)
    with client.session.keep_alive(0.05):
        for _ in range(2):
            req = server.next()
            assert (req.method, req.path) == ('POST', '/v1/api/tickle')
    time.sleep(0.1)
    while not server.seen.empty():
        server.seen.get()
    time.sleep(0.2)
    assert server.seen.empty(), 'no tickle after close'


def test_raw_requests_and_the_regulatory_snapshot(server: Server) -> None:
    client = gateway(server.root)
    client.market.regulatory_snapshot(conid=265598)
    req = server.next()
    assert (req.path, req.query) == ('/v1/api/md/regsnapshot', [('conid', '265598')])
    assert client.request('GET', 'iserver/accounts', query={'a': 1}) == {}
    req = server.next()
    assert (req.path, req.query) == ('/v1/api/iserver/accounts', [('a', '1')])
    client.request('POST', 'iserver/x', body={'b': True})
    assert server.next().json() == {'b': True}


async def test_async_raw_requests_and_keep_alive(server: Server) -> None:
    client = await web.connect_async(f'{server.root}/v1/api', pacing=False)
    assert await client.request('GET', 'iserver/accounts') == {}
    assert server.next().path == '/v1/api/iserver/accounts'
    client.session.keep_alive(0.05).close()
    with pytest.raises(
        ibkit.errors.InvalidArgumentError, match='OAuth 2.0 credentials'
    ):
        await client.gw_request('GET', 'v1/accounts')


# ---- the WebSocket ---------------------------------------------------------------


class FakeWs:
    """Answers ``POST /tickle`` with a session, then accepts the WebSocket,
    confirms the session and sends ``messages``; frames from the client are
    in ``received``."""

    def __init__(self, messages: list[str]) -> None:
        self.listener = socket.create_server(('127.0.0.1', 0))
        self.root = f'http://127.0.0.1:{self.listener.getsockname()[1]}'
        self.messages = messages
        self.upgrade = ''
        self.received: list[str] = []
        threading.Thread(target=self.run, daemon=True).start()

    def run(self) -> None:
        tickle, _ = self.listener.accept()
        tickle.recv(65536)
        body = b'{"session":"abc123"}'
        tickle.sendall(
            b'HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: %d\r\nConnection: close\r\n\r\n%s'
            % (len(body), body)
        )
        tickle.close()
        ws, _ = self.listener.accept()
        head = ws.recv(65536).decode()
        self.upgrade = head
        key = next(
            line.split(': ', 1)[1]
            for line in head.split('\r\n')
            if line.lower().startswith('sec-websocket-key')
        )
        accept = base64.b64encode(
            hashlib.sha1(
                (key + '258EAFA5-E914-47DA-95CA-C5AB0DC85B11').encode()
            ).digest()
        ).decode()
        ws.sendall(
            f'HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n'.encode()
        )
        for text in ['{"topic":"system","success":"user1"}', *self.messages]:
            data = text.encode()
            ws.sendall(bytes([0x81, len(data)]) + data)
        ws.settimeout(5)
        try:
            while True:
                head2 = ws.recv(2)
                if len(head2) < 2:
                    return
                n = head2[1] & 0x7F
                if n == 126:
                    n = int.from_bytes(ws.recv(2), 'big')
                mask = ws.recv(4)
                payload = bytearray(ws.recv(n))
                if head2[0] & 0x0F == 1:
                    self.received.append(
                        bytes(b ^ mask[i % 4] for i, b in enumerate(payload)).decode()
                    )
        except OSError:
            return


MARKET = '{"topic":"smd+265598","31":"150.25","conid":265598}'


def test_stream_reads_messages_and_sends_subscriptions() -> None:
    fake = FakeWs([MARKET])
    client = gateway(fake.root)
    with client.stream(heartbeat=None, renew_market_data=None) as messages:
        assert 'cookie' in fake.upgrade.lower() and 'api=abc123' in fake.upgrade
        messages.subscribe_market_data(265598, ['31'])
        messages.subscribe_pnl()
        for message in messages:
            if message.topic == 'smd':
                break
        assert (message.args, message.data['31']) == (('265598',), '150.25')
        for _ in range(100):
            if len(fake.received) >= 2:
                break
            time.sleep(0.02)
        assert (
            fake.received[0].startswith('smd+265598+') and fake.received[1] == 'spl+{}'
        )
    assert list(messages) == [], 'a closed stream ends'


async def test_async_stream() -> None:
    fake = FakeWs([MARKET])
    client = await web.connect_async(f'{fake.root}/v1/api', pacing=False)
    async with await client.stream(heartbeat=None, renew_market_data=None) as messages:
        async for message in messages:
            if message.topic == 'smd':
                break
        messages.send('ech+hb')
    assert message.data['conid'] == 265598


def test_a_waiting_stream_stops_on_ctrl_c() -> None:
    fake = FakeWs([])
    messages = gateway(fake.root).stream(heartbeat=None, renew_market_data=None)
    threading.Timer(0.3, _thread.interrupt_main).start()
    started = time.monotonic()
    with pytest.raises(KeyboardInterrupt):
        for _ in messages:
            pass
    assert time.monotonic() - started < 2


def test_stream_needs_an_http_base_url() -> None:
    client = web.connect('localhost:5000/v1/api')
    with pytest.raises(
        ibkit.errors.InvalidArgumentError, match='not http:// or https://'
    ):
        client.stream(session='s')


# ---- parity ----------------------------------------------------------------------

PAIRS: list[tuple[type, type]] = [
    (vars(web)[name.removeprefix('Async')], vars(web)[name])
    for name in web.__all__
    if name.startswith('Async')
]


def shapes(cls: type) -> dict[str, str]:
    out: dict[str, str] = {
        name: f'attribute: {hint}'
        for name, hint in inspect.get_annotations(cls).items()
    }
    for name, member in vars(cls).items():
        if name.startswith('_'):
            continue
        if isinstance(member, property):
            assert member.fget is not None
            out[name] = f'property: {inspect.signature(member.fget).return_annotation}'
        else:
            out[name] = f'method: {inspect.signature(member)}'
    return {name: shape.replace('Async', '') for name, shape in out.items()}


def test_every_web_class_has_an_async_twin() -> None:
    assert len(PAIRS) == 27, sorted(s.__name__ for s, _ in PAIRS)


@pytest.mark.parametrize('sync, async_', PAIRS, ids=[s.__name__ for s, _ in PAIRS])
def test_sync_and_async_web_classes_match(sync: type, async_: type) -> None:
    assert shapes(sync) == shapes(async_)
    # Every method that sends a request is a coroutine; the stream's
    # subscriptions and the keep-alive only send on the open connection.
    sends = async_ not in (web.AsyncWebStream,)
    for name, member in vars(async_).items():
        if not name.startswith('_') and callable(member):
            waits = sends and name not in ('keep_alive',)
            assert inspect.iscoroutinefunction(member) == waits, name
            assert not inspect.iscoroutinefunction(vars(sync)[name]), name


def test_connect_and_connect_async_match() -> None:
    assert (
        inspect.signature(web.connect).parameters
        == inspect.signature(web.connect_async).parameters
    )


def test_models_are_frozen_and_keyword_only() -> None:
    o = order()
    with pytest.raises(AttributeError):
        o.conid = 1  # pyright: ignore[reportAttributeAccessIssue]
    with pytest.raises(TypeError):
        models.SingleOrderSubmissionRequest(265598)  # pyright: ignore[reportCallIssue]
    assert json.loads(json.dumps(wire(o)))['cOID'] == 'my-1'


def test_ibkit_does_not_import_the_web_api() -> None:
    code = 'import sys, ibkit; assert "ibkit.web" not in sys.modules'
    subprocess.run([sys.executable, '-c', code], check=True)


# ---- answers, the remaining flows and stream frames ------------------------------


def test_every_model_resolves_its_types() -> None:
    classes = [
        c
        for c in vars(models).values()
        if isinstance(c, type) and dataclasses.is_dataclass(c)
    ]
    assert len(classes) > 600
    for cls in classes:
        _layout(cls)


def test_answers_decode_as_their_types() -> None:
    # Both forms of an untagged answer.
    placed = decode(
        models.OrdersPlaceResponse, [{'order_id': '1', 'order_status': 'Submitted'}]
    )
    assert placed == (models.OrderAnswer(order_id='1', order_status='Submitted'),)
    problem = decode(
        models.OrdersPlaceResponse, {'error': 'no permissions', 'orderId': 3}
    )
    assert problem == models.OrderProblem(error='no permissions', order_id=3)
    # A map of models and a list result.
    allocation = decode(
        models.AllocationResponse,
        {'allocations': {'SECTOR': {'long': {'total': {'nav': 5.5}}}}},
    )
    assert allocation.allocations is not None
    long = allocation.allocations['SECTOR'].long
    assert long is not None and long.total is not None and long.total.nav == 5.5
    answers = decode(list[models.OrderAnswer], [{'id': 'q1', 'message': ['Sure?']}])
    assert answers[0].message == ('Sure?',)
    # An enum value from the spec is a member; another stays a str.
    ticket = {
        'conid': 1,
        'orderType': 'LMT',
        'side': 'BUY',
        'tif': 'DAY',
        'quantity': 1.0,
    }
    assert (
        decode(models.SingleOrderSubmissionRequest, ticket).side
        is models.SingleOrderSubmissionRequestSide.BUY
    )
    short = decode(models.SingleOrderSubmissionRequest, {**ticket, 'side': 'SSHORT'})
    assert short.side == 'SSHORT' and not isinstance(
        short.side, models.SingleOrderSubmissionRequestSide
    )


async def test_flex_refuses_a_period_out_of_range() -> None:
    client = web.connect('http://127.0.0.1:9/v1/api')
    with pytest.raises(ibkit.errors.InvalidArgumentError, match='Flex period'):
        client.flex.statement('token', 'q1', period=70000)
    with pytest.raises(ibkit.errors.InvalidArgumentError, match='Flex period'):
        await (await web.connect_async('http://127.0.0.1:9/v1/api')).flex.statement(
            'token', 'q1', period=70000
        )


def test_third_party_oauth_and_the_hmds_scanner(tmp_path: Path) -> None:
    s = serve(
        (
            JSON,
            '{"oauth_token":"req-1","oauth_token_secret":"sec","access_token":"acc"}',
        )
    )
    key = private_key_pem()
    oauth = web.OAuthConfig('TESTCONS', '', '', key, key, 'ff')
    client = web.connect(f'{s.root}/v1/api', oauth=oauth, pacing=False)
    assert client.auth.request_token() == 'req-1'
    req = s.next()
    assert (req.method, req.path) == ('POST', '/v1/api/oauth/request_token')
    assert 'oauth_callback="oob"' in req.headers['authorization']
    client.auth.access_token(request_token='req-1', verifier='v1')
    req = s.next()
    assert (
        req.path == '/v1/api/oauth/access_token'
        and 'oauth_verifier="v1"' in req.headers['authorization']
    )
    s.stop()
    s = serve((JSON, '{"scan_type_list":[]}'))
    assert gateway(s.root).scanner.hmds_params() == {'scan_type_list': []}
    assert s.next().path == '/v1/api/hmds/scanner/params'
    s.stop()


def test_stream_subscriptions_send_ibkrs_frames() -> None:
    fake = FakeWs([])
    with gateway(fake.root).stream(heartbeat=None, renew_market_data=None) as messages:
        messages.unsubscribe_market_data(265598)
        messages.subscribe_orders(['filled'])
        messages.subscribe_trades(True, 2)
        messages.subscribe_account_summary('U1')
        messages.subscribe_account_ledger('U1')
        messages.subscribe_book_trader('U1', 265598, 'SMART')
        messages.exercise_options(265598)
        for _ in range(250):
            if len(fake.received) >= 7:
                break
            time.sleep(0.02)
    topics = [frame.split('+', 1)[0] for frame in fake.received]
    assert topics == ['umd', 'sor', 'str', 'ssd', 'sld', 'sbd', 'shs'], fake.received
    assert fake.received[0] == 'umd+265598+{}'


# Each topic method and the frame that IBKR's Websocket reference gives for it.
TOPIC_FRAMES: list[tuple[str, tuple[Any, ...], dict[str, Any], str]] = [
    (
        'subscribe_market_history',
        (265598,),
        {'exchange': 'ISLAND', 'period': '1d', 'bar': '1hour', 'outside_rth': False},
        'smh+265598+{"exchange":"ISLAND","period":"1d","bar":"1hour","outsideRth":false}',
    ),
    ('unsubscribe_market_history', ('42',), {}, 'umh+42'),
    ('unsubscribe_book_trader', ('U1',), {}, 'ubd+U1'),
    ('unsubscribe_orders', (), {}, 'uor+{}'),
    ('unsubscribe_trades', (), {}, 'utr'),
    ('unsubscribe_pnl', (), {}, 'upl+{}'),
    ('unsubscribe_account_summary', ('U1',), {}, 'usd+U1+{}'),
    ('unsubscribe_account_ledger', ('U1',), {}, 'uld+U1+{}'),
    (
        'submit_exercise',
        ('ex1', web.ExerciseInput.SUBMIT, 2.0, True),
        {},
        'inp+exercise+{"action":"user_input","data":{"id":"ex1","user_action":"submit","exercise":{"allowed":"not_shown","make_final":true,"value":2.0}}}',
    ),
]


def wait_for(fake: FakeWs, count: int) -> None:
    for _ in range(250):
        if len(fake.received) >= count:
            return
        time.sleep(0.02)


@pytest.mark.parametrize(
    'method, args, kwargs, frame', TOPIC_FRAMES, ids=[t[0] for t in TOPIC_FRAMES]
)
def test_a_topic_method_sends_its_frame(
    method: str, args: tuple[Any, ...], kwargs: dict[str, Any], frame: str
) -> None:
    fake = FakeWs([])
    with gateway(fake.root).stream(heartbeat=None, renew_market_data=None) as messages:
        vars(web.WebStream)[method](messages, *args, **kwargs)
        wait_for(fake, 1)
    assert fake.received == [frame]


async def test_the_async_topic_methods_send_their_frames() -> None:
    fake = FakeWs([])
    client = await web.connect_async(f'{fake.root}/v1/api', pacing=False)
    async with await client.stream(heartbeat=None, renew_market_data=None) as messages:
        for method, args, kwargs, _ in TOPIC_FRAMES:
            vars(web.AsyncWebStream)[method](messages, *args, **kwargs)
        await asyncio.to_thread(wait_for, fake, len(TOPIC_FRAMES))
    assert fake.received == [frame for *_, frame in TOPIC_FRAMES]


def flex_server() -> Server:
    s = Server([]).start()
    sent = f'<FlexStatementResponse><Status>Success</Status><ReferenceCode>R1</ReferenceCode><Url>{s.root}/GetStatement</Url></FlexStatementResponse>'
    s.replies = [
        ('text/xml', sent),
        ('text/xml', '<FlexQueryResponse>ok</FlexQueryResponse>'),
    ]
    return s


def test_flex_statement_requests_and_reads_the_statement() -> None:
    s = flex_server()
    client = web.connect('http://127.0.0.1:9/v1/api', flex_url=s.root)
    xml = client.flex.statement('tok', 'q1', period=('20260101', '20260131'))
    assert xml == '<FlexQueryResponse>ok</FlexQueryResponse>'
    send, statement = s.next(), s.next()
    assert (
        send.path == '/SendRequest'
        and ('q', 'q1') in send.query
        and ('fd', '20260101') in send.query
    )
    assert (statement.path, ('q', 'R1') in statement.query) == ('/GetStatement', True)
    s.stop()


async def test_async_connect_with_oauth2_and_flex() -> None:
    s = serve((JSON, TOKEN))
    async with web.connect_async(
        f'{s.root}/v1/api', oauth2=oauth2_config(s.root), pacing=False
    ) as client:
        assert client.live_session_token == 'acc-1'
    assert s.next().path == '/gw/api/v1/sso-sessions'
    s.stop()
    f = flex_server()
    client = await web.connect_async('http://127.0.0.1:9/v1/api', flex_url=f.root)
    assert (
        await client.flex.statement('tok', 'q1', period=7)
        == '<FlexQueryResponse>ok</FlexQueryResponse>'
    )
    assert ('p', '7') in f.next().query
    f.stop()
