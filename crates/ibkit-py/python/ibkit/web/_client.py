"""The Web API clients of ``ibkit.web.connect`` (blocking) and
``ibkit.web.connect_async`` (asyncio). The namespaces (``web.orders``,
``web.portfolio``, ...) are generated in ``_api.py``; this module has the
client options, the WebSocket stream, the Flex Web Service and raw
requests."""

from __future__ import annotations

import re
from collections.abc import Generator, Mapping, Sequence
from dataclasses import dataclass
from enum import StrEnum
from types import TracebackType
from typing import Any, Literal, TypedDict

from .. import _ibkit
from .._client import _AsyncStream, _Stream
from ..models import from_wire, wire
from ._api import AsyncNamespaces, Namespaces

__all__ = [
    'GATEWAY_URL',
    'OAUTH_URL',
    'AsyncClient',
    'AsyncFlex',
    'AsyncWebStream',
    'Client',
    'Connecting',
    'Flex',
    'OAuth2Config',
    'OAuthConfig',
    'WebMessage',
    'WebStream',
    'connect',
    'connect_async',
]

#: The local Client Portal Gateway.
GATEWAY_URL = 'https://localhost:5000/v1/api'
#: IBKR's Web API for OAuth sessions.
OAUTH_URL = 'https://api.ibkr.com/v1/api'

#: A Flex period: the one saved in the query, ``(from, to)`` as
#: ``'yyyyMMdd'``, or the last that many days (at most 365).
FlexPeriod = Literal['saved'] | tuple[str, str] | int


@dataclass(slots=True, frozen=True)
class OAuthConfig:
    """OAuth 1.0a credentials of a first-party consumer: the live session
    token is derived with Diffie-Hellman (``web.auth.oauth1_init``)."""

    consumer_key: str
    access_token: str
    access_token_secret: str
    encryption_key: str
    """PEM of the private encryption key."""
    signature_key: str
    """PEM of the private signature key."""
    dh_prime: str
    """The Diffie-Hellman prime, in hex."""
    dh_generator: int | None = None
    realm: str | None = None


@dataclass(slots=True, frozen=True)
class OAuth2Config:
    """OAuth 2.0 credentials: a signed client assertion gets the access token
    (``web.auth.oauth2_init``)."""

    client_id: str
    key_id: str
    credential: str
    private_key: str
    """PEM of the private key that signs the client assertion."""
    ip: str
    scope: str | None = None
    auth_url: str | None = None


class _ClientOptions(TypedDict):
    baseUrl: str
    acceptInvalidCerts: bool
    timeout: float
    oauth: dict[str, Any] | None
    oauth2: dict[str, Any] | None
    pacing: bool
    flexUrl: str | None


def _core(
    base_url: str | None,
    oauth: OAuthConfig | None,
    oauth2: OAuth2Config | None,
    accept_invalid_certs: bool | None,
    timeout: float,
    pacing: bool,
    flex_url: str | None,
) -> _ibkit.WebClientCore:
    url = base_url or (
        OAUTH_URL if oauth is not None or oauth2 is not None else GATEWAY_URL
    )
    local = re.search(r'//(localhost|127\.0\.0\.1)[:/]', url) is not None
    options: _ClientOptions = {
        'baseUrl': url,
        'acceptInvalidCerts': local
        if accept_invalid_certs is None
        else accept_invalid_certs,
        'timeout': timeout,
        'oauth': wire(oauth),
        'oauth2': wire(oauth2),
        'pacing': pacing,
        'flexUrl': flex_url,
    }
    return _ibkit.WebClientCore(options)


def _init(oauth: OAuthConfig | None, oauth2: OAuth2Config | None) -> str | None:
    """The OAuth session start that ``connect`` runs: none for the gateway,
    and none for third-party OAuth 1.0a before it has an access token
    (``auth.request_token`` and ``auth.access_token`` get one)."""
    if oauth2 is not None:
        return 'auth.oauth2_init'
    if oauth is not None and oauth.access_token:
        return 'auth.oauth1_init'
    return None


def connect(
    base_url: str | None = None,
    *,
    oauth: OAuthConfig | None = None,
    oauth2: OAuth2Config | None = None,
    accept_invalid_certs: bool | None = None,
    timeout: float = 30.0,
    pacing: bool = True,
    flex_url: str | None = None,
) -> Client:
    """A client of IBKR's Web API at ``base_url``: the local Client Portal
    Gateway (``GATEWAY_URL``, the default; log in in its browser page
    first) or, with ``oauth`` or ``oauth2`` credentials, ``OAUTH_URL``.
    With credentials it starts the OAuth session (``auth.oauth1_init`` or
    ``auth.oauth2_init``), so the client is ready for requests.

    ``accept_invalid_certs`` defaults to true for localhost (the gateway's
    self-signed certificate); ``timeout`` bounds each request in seconds;
    ``pacing`` keeps IBKR's rate limits; ``flex_url`` replaces IBKR's Flex
    Web Service (for a test server)."""
    core = _core(
        base_url, oauth, oauth2, accept_invalid_certs, timeout, pacing, flex_url
    )
    op = _init(oauth, oauth2)
    if op is not None:
        core.call(op, [False], True)
    return Client(core)


def connect_async(
    base_url: str | None = None,
    *,
    oauth: OAuthConfig | None = None,
    oauth2: OAuth2Config | None = None,
    accept_invalid_certs: bool | None = None,
    timeout: float = 30.0,
    pacing: bool = True,
    flex_url: str | None = None,
) -> Connecting:
    """Like ``connect``, for asyncio: ``client = await connect_async()`` or
    ``async with connect_async() as client:``."""
    core = _core(
        base_url, oauth, oauth2, accept_invalid_certs, timeout, pacing, flex_url
    )
    return Connecting(core, _init(oauth, oauth2))


class Connecting:
    """A Web API client whose OAuth session is starting; await it, or use it
    with ``async with``."""

    def __init__(self, core: _ibkit.WebClientCore, init: str | None) -> None:
        self._core: _ibkit.WebClientCore = core
        self._init: str | None = init

    async def _connect(self) -> AsyncClient:
        if self._init is not None:
            await self._core.call(self._init, [False], False)
        return AsyncClient(self._core)

    def __await__(self) -> Generator[Any, None, AsyncClient]:
        return self._connect().__await__()

    async def __aenter__(self) -> AsyncClient:
        return await self._connect()

    async def __aexit__(
        self,
        exc_type: type[BaseException] | None,
        exc: BaseException | None,
        tb: TracebackType | None,
    ) -> None:
        pass


class _StreamOptions(TypedDict):
    session: str | None
    oauthToken: str | None
    bearerToken: str | None
    acceptInvalidCerts: bool
    heartbeat: float | None
    confirmTimeout: float | None
    renewMarketData: float | None


def _flex_period(period: FlexPeriod) -> Any:
    if isinstance(period, tuple):
        return {'range': {'from': period[0], 'to': period[1]}}
    if isinstance(period, int):
        return {'days': period}
    return period


class Client(Namespaces):
    """A client of IBKR's Web API; made by ``ibkit.web.connect``. Its
    namespaces share the session, the cookies, the OAuth tokens and the
    rate limits."""

    flex: Flex

    def __init__(self, core: _ibkit.WebClientCore) -> None:
        super().__init__(core)
        self._core: _ibkit.WebClientCore = core
        self.flex = Flex(core)

    @property
    def live_session_token(self) -> str | None:
        """The OAuth live session token (1.0a) or bearer token (2.0), when
        the session has one that has not expired."""
        return self._core.live_session_token()

    def stream(
        self,
        *,
        session: str | None = None,
        oauth_token: str | None = None,
        bearer_token: str | None = None,
        accept_invalid_certs: bool = False,
        heartbeat: float | None = 30.0,
        confirm_timeout: float | None = 10.0,
        renew_market_data: float | None = 600.0,
    ) -> WebStream:
        """Open the WebSocket (``wss://<host>/v1/api/ws``) with this client's
        session. Credentials left ``None`` come from the client: the session
        id from ``POST /tickle``, the OAuth 1.0a access token or the OAuth
        2.0 bearer token. ``heartbeat`` (seconds), the wait for the session
        confirmation and the renewal of market data subscriptions take
        ``None`` for none."""
        options: _StreamOptions = {
            'session': session,
            'oauthToken': oauth_token,
            'bearerToken': bearer_token,
            'acceptInvalidCerts': accept_invalid_certs,
            'heartbeat': heartbeat,
            'confirmTimeout': confirm_timeout,
            'renewMarketData': renew_market_data,
        }
        return WebStream(self._core.stream(options, True))

    def request(
        self,
        method: str,
        path: str,
        *,
        query: Mapping[str, object] | None = None,
        body: object = None,
    ) -> Any:
        """Send any request to a ``/v1/api`` path, for an endpoint that this
        API does not have, and return the JSON answer."""
        return self._core.request(
            method, path, wire(query or {}), wire(body), False, True
        )

    def gw_request(
        self,
        method: str,
        path: str,
        *,
        query: Mapping[str, object] | None = None,
        body: object = None,
    ) -> Any:
        """Send any request to a ``/gw/api`` path with the OAuth 2.0 access
        token; a POST or PATCH body is sent as a signed JWT."""
        return self._core.request(
            method, path, wire(query or {}), wire(body), True, True
        )


class AsyncClient(AsyncNamespaces):
    """A client of IBKR's Web API for asyncio; made by
    ``ibkit.web.connect_async``. The calls that send a request are
    coroutines."""

    flex: AsyncFlex

    def __init__(self, core: _ibkit.WebClientCore) -> None:
        super().__init__(core)
        self._core: _ibkit.WebClientCore = core
        self.flex = AsyncFlex(core)

    @property
    def live_session_token(self) -> str | None:
        """The OAuth live session token (1.0a) or bearer token (2.0), when
        the session has one that has not expired."""
        return self._core.live_session_token()

    async def stream(
        self,
        *,
        session: str | None = None,
        oauth_token: str | None = None,
        bearer_token: str | None = None,
        accept_invalid_certs: bool = False,
        heartbeat: float | None = 30.0,
        confirm_timeout: float | None = 10.0,
        renew_market_data: float | None = 600.0,
    ) -> AsyncWebStream:
        """Open the WebSocket (``wss://<host>/v1/api/ws``) with this client's
        session. Credentials left ``None`` come from the client: the session
        id from ``POST /tickle``, the OAuth 1.0a access token or the OAuth
        2.0 bearer token. ``heartbeat`` (seconds), the wait for the session
        confirmation and the renewal of market data subscriptions take
        ``None`` for none."""
        options: _StreamOptions = {
            'session': session,
            'oauthToken': oauth_token,
            'bearerToken': bearer_token,
            'acceptInvalidCerts': accept_invalid_certs,
            'heartbeat': heartbeat,
            'confirmTimeout': confirm_timeout,
            'renewMarketData': renew_market_data,
        }
        return AsyncWebStream(await self._core.stream(options, False))

    async def request(
        self,
        method: str,
        path: str,
        *,
        query: Mapping[str, object] | None = None,
        body: object = None,
    ) -> Any:
        """Send any request to a ``/v1/api`` path, for an endpoint that this
        API does not have, and return the JSON answer."""
        return await self._core.request(
            method, path, wire(query or {}), wire(body), False, False
        )

    async def gw_request(
        self,
        method: str,
        path: str,
        *,
        query: Mapping[str, object] | None = None,
        body: object = None,
    ) -> Any:
        """Send any request to a ``/gw/api`` path with the OAuth 2.0 access
        token; a POST or PATCH body is sent as a signed JWT."""
        return await self._core.request(
            method, path, wire(query or {}), wire(body), True, False
        )


class Flex:
    """The Flex Web Service. It uses a Flex token, not the Web API session."""

    def __init__(self, core: _ibkit.WebClientCore) -> None:
        self._core: _ibkit.WebClientCore = core

    def statement(
        self, token: str, query_id: str, *, period: FlexPeriod = 'saved'
    ) -> str:
        """The statement of Flex query ``query_id`` for ``period``, as XML.
        Polls up to 10 times, 5 s apart, while IBKR builds it."""
        return self._core.flex_statement(token, query_id, _flex_period(period), True)


class AsyncFlex:
    """The Flex Web Service. It uses a Flex token, not the Web API session."""

    def __init__(self, core: _ibkit.WebClientCore) -> None:
        self._core: _ibkit.WebClientCore = core

    async def statement(
        self, token: str, query_id: str, *, period: FlexPeriod = 'saved'
    ) -> str:
        """The statement of Flex query ``query_id`` for ``period``, as XML.
        Polls up to 10 times, 5 s apart, while IBKR builds it."""
        return await self._core.flex_statement(
            token, query_id, _flex_period(period), False
        )


@dataclass(slots=True, frozen=True)
class WebMessage:
    """One WebSocket message: its ``topic`` (``None`` for a message without
    one), the arguments of the topic (``smd+265598`` has ``['265598']``) and
    the JSON."""

    topic: str | None
    args: tuple[str, ...]
    data: Any


class ExerciseInput(StrEnum):
    """The answer to an option exercise prompt of ``exercise_options``."""

    SUBMIT = 'submit'
    """Exercise ``quantity`` (``make_final`` makes it final)."""
    CONTINUE = 'continue'
    """Go on after a warning."""
    CANCEL = 'cancel'


class _MarketHistoryParams(TypedDict, total=False):
    exchange: str
    period: str
    bar: str
    outsideRth: bool
    source: str
    format: str


def _market_history_params(
    exchange: str | None,
    period: str | None,
    bar: str | None,
    outside_rth: bool | None,
    source: str | None,
    format: str | None,
) -> _MarketHistoryParams:
    params: _MarketHistoryParams = {}
    if exchange is not None:
        params['exchange'] = exchange
    if period is not None:
        params['period'] = period
    if bar is not None:
        params['bar'] = bar
    if outside_rth is not None:
        params['outsideRth'] = outside_rth
    if source is not None:
        params['source'] = source
    if format is not None:
        params['format'] = format
    return params


class WebStream(_Stream[WebMessage]):
    """The Web API WebSocket: iterate for its messages. Leaving the loop or
    the ``with`` block, or ``close()``, closes it; ``close()`` from another
    thread ends a waiting loop."""

    def __init__(self, core: _ibkit.WebStreamCore) -> None:
        super().__init__(core, lambda value: from_wire(WebMessage, value, tws=False))
        self._core: _ibkit.WebStreamCore = core

    def close(self) -> None:
        self._core.close()

    def send(self, text: str) -> None:
        """Send a raw frame, such as ``'smd+265598+{"fields":["31"]}'``."""
        self._core.send(text)

    def subscribe_market_data(self, conid: int, fields: Sequence[str]) -> None:
        self._core.subscribe_market_data(conid, list(fields))

    def unsubscribe_market_data(self, conid: int) -> None:
        self._core.unsubscribe_market_data(conid)

    def subscribe_orders(self, filters: Sequence[str] = ()) -> None:
        self._core.subscribe_orders(list(filters))

    def subscribe_pnl(self) -> None:
        self._core.subscribe_pnl()

    def subscribe_trades(
        self, realtime_updates_only: bool = False, days: int | None = None
    ) -> None:
        self._core.subscribe_trades(realtime_updates_only, days)

    def subscribe_account_summary(self, account_id: str) -> None:
        self._core.subscribe_account_summary(account_id)

    def subscribe_account_ledger(self, account_id: str) -> None:
        self._core.subscribe_account_ledger(account_id)

    def subscribe_book_trader(
        self, account_id: str, conid: int, exchange: str | None = None
    ) -> None:
        self._core.subscribe_book_trader(account_id, conid, exchange)

    def exercise_options(self, conid: int) -> None:
        self._core.exercise_options(conid)

    def subscribe_market_history(
        self,
        conid: int,
        *,
        exchange: str | None = None,
        period: str | None = None,
        bar: str | None = None,
        outside_rth: bool | None = None,
        source: str | None = None,
        format: str | None = None,
    ) -> None:
        """Stream the historical bars of ``conid`` (``smh``), for example
        ``period='1d', bar='1hour'``; IBKR answers with a ``serverId`` for
        ``unsubscribe_market_history``. An unset parameter is not sent."""
        params = _market_history_params(
            exchange, period, bar, outside_rth, source, format
        )
        self._core.subscribe_market_history(conid, params)

    def unsubscribe_market_history(self, server_id: str) -> None:
        """Stop the bars of the ``serverId`` that IBKR sent for them."""
        self._core.unsubscribe_market_history(server_id)

    def unsubscribe_book_trader(self, account_id: str) -> None:
        self._core.unsubscribe_book_trader(account_id)

    def unsubscribe_orders(self) -> None:
        self._core.unsubscribe_orders()

    def unsubscribe_trades(self) -> None:
        self._core.unsubscribe_trades()

    def unsubscribe_pnl(self) -> None:
        self._core.unsubscribe_pnl()

    def unsubscribe_account_summary(self, account_id: str) -> None:
        self._core.unsubscribe_account_summary(account_id)

    def unsubscribe_account_ledger(self, account_id: str) -> None:
        self._core.unsubscribe_account_ledger(account_id)

    def submit_exercise(
        self,
        id: str,
        user_action: ExerciseInput,
        quantity: float | None = None,
        make_final: bool = False,
    ) -> None:
        """Answer the exercise prompt ``id`` (the ``id`` of the last
        ``shs+exercise`` or ``inp+exercise`` message): submit ``quantity``,
        continue after a warning, or cancel."""
        self._core.submit_exercise(
            id, ExerciseInput(user_action).value, quantity, make_final
        )


class AsyncWebStream(_AsyncStream[WebMessage]):
    """The Web API WebSocket: ``async for`` its messages. Leaving the loop
    or the ``async with`` block, or ``close()``, closes it; ``close()`` from
    another task ends a waiting loop."""

    def __init__(self, core: _ibkit.WebStreamCore) -> None:
        super().__init__(core, lambda value: from_wire(WebMessage, value, tws=False))
        self._core: _ibkit.WebStreamCore = core

    def close(self) -> None:
        self._core.close()

    def send(self, text: str) -> None:
        """Send a raw frame, such as ``'smd+265598+{"fields":["31"]}'``."""
        self._core.send(text)

    def subscribe_market_data(self, conid: int, fields: Sequence[str]) -> None:
        self._core.subscribe_market_data(conid, list(fields))

    def unsubscribe_market_data(self, conid: int) -> None:
        self._core.unsubscribe_market_data(conid)

    def subscribe_orders(self, filters: Sequence[str] = ()) -> None:
        self._core.subscribe_orders(list(filters))

    def subscribe_pnl(self) -> None:
        self._core.subscribe_pnl()

    def subscribe_trades(
        self, realtime_updates_only: bool = False, days: int | None = None
    ) -> None:
        self._core.subscribe_trades(realtime_updates_only, days)

    def subscribe_account_summary(self, account_id: str) -> None:
        self._core.subscribe_account_summary(account_id)

    def subscribe_account_ledger(self, account_id: str) -> None:
        self._core.subscribe_account_ledger(account_id)

    def subscribe_book_trader(
        self, account_id: str, conid: int, exchange: str | None = None
    ) -> None:
        self._core.subscribe_book_trader(account_id, conid, exchange)

    def exercise_options(self, conid: int) -> None:
        self._core.exercise_options(conid)

    def subscribe_market_history(
        self,
        conid: int,
        *,
        exchange: str | None = None,
        period: str | None = None,
        bar: str | None = None,
        outside_rth: bool | None = None,
        source: str | None = None,
        format: str | None = None,
    ) -> None:
        """Stream the historical bars of ``conid`` (``smh``), for example
        ``period='1d', bar='1hour'``; IBKR answers with a ``serverId`` for
        ``unsubscribe_market_history``. An unset parameter is not sent."""
        params = _market_history_params(
            exchange, period, bar, outside_rth, source, format
        )
        self._core.subscribe_market_history(conid, params)

    def unsubscribe_market_history(self, server_id: str) -> None:
        """Stop the bars of the ``serverId`` that IBKR sent for them."""
        self._core.unsubscribe_market_history(server_id)

    def unsubscribe_book_trader(self, account_id: str) -> None:
        self._core.unsubscribe_book_trader(account_id)

    def unsubscribe_orders(self) -> None:
        self._core.unsubscribe_orders()

    def unsubscribe_trades(self) -> None:
        self._core.unsubscribe_trades()

    def unsubscribe_pnl(self) -> None:
        self._core.unsubscribe_pnl()

    def unsubscribe_account_summary(self, account_id: str) -> None:
        self._core.unsubscribe_account_summary(account_id)

    def unsubscribe_account_ledger(self, account_id: str) -> None:
        self._core.unsubscribe_account_ledger(account_id)

    def submit_exercise(
        self,
        id: str,
        user_action: ExerciseInput,
        quantity: float | None = None,
        make_final: bool = False,
    ) -> None:
        """Answer the exercise prompt ``id`` (the ``id`` of the last
        ``shs+exercise`` or ``inp+exercise`` message): submit ``quantity``,
        continue after a warning, or cancel."""
        self._core.submit_exercise(
            id, ExerciseInput(user_action).value, quantity, make_final
        )
