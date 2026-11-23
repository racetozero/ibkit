"""IBKR's Web API (Client Portal Gateway and OAuth) in the shape of the TWS
API::

    from ibkit import web

    client = web.connect()  # the local gateway, after logging in there
    for account in client.accounts.list().accounts or ():
        print(account)
    order = web.models.SingleOrderSubmissionRequest(conid=265598, side='BUY', order_type='LMT', price=150.0, quantity=1, tif='DAY')
    placed = client.orders.place_confirmed('U1234567', orders=[order], max_replies=3)

    with client.stream() as messages:  # the WebSocket
        messages.subscribe_market_data(265598, ['31', '84', '86'])
        for message in messages:
            print(message.topic, message.data)

Every operation of IBKR's Web API is a method of a namespace
(``client.orders``, ``client.portfolio``, ``client.banking``, ...): path
parameters are positional, query parameters and bodies keyword-only, and
the answers are the frozen data classes of ``ibkit.web.models``.
``web.connect_async`` gives the asyncio client with the same names; its
calls that send a request are coroutines (``client = await
web.connect_async()``). With OAuth credentials (``oauth=web.OAuthConfig(...)``
or ``oauth2=web.OAuth2Config(...)``) both start the OAuth session, so the
client is ready. ``client.session.keep_alive()`` tickles the session,
``client.flex.statement`` reads Flex queries, and ``client.request`` sends
any other request.
"""

from ..errors import DecodeError, HttpStatusError, OAuthError, WebOrderRejectedError
from . import _api, models
from ._api import *
from ._client import (
    GATEWAY_URL,
    OAUTH_URL,
    AsyncClient,
    AsyncFlex,
    AsyncWebStream,
    Client,
    Connecting,
    ExerciseInput,
    Flex,
    OAuth2Config,
    OAuthConfig,
    WebMessage,
    WebStream,
    connect,
    connect_async,
)
from ._wire import KeepAlive, WebFile

__all__ = [
    'GATEWAY_URL',
    'OAUTH_URL',
    'AsyncClient',
    'AsyncFlex',
    'AsyncWebStream',
    'Client',
    'Connecting',
    'DecodeError',
    'ExerciseInput',
    'Flex',
    'HttpStatusError',
    'KeepAlive',
    'OAuth2Config',
    'OAuthConfig',
    'OAuthError',
    'WebFile',
    'WebMessage',
    'WebOrderRejectedError',
    'WebStream',
    'connect',
    'connect_async',
    'models',
]
__all__ += _api.__all__
