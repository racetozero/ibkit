"""Error classes; the same kinds as in the Node package.

``ConnectionError``, ``TimeoutError`` and ``InvalidArgumentError`` also
derive from the built-in ``ConnectionError``, ``TimeoutError`` and
``ValueError``, so ``except TimeoutError`` keeps working. They are not in
``ibkit.__all__``: ``from ibkit import *`` must not hide the built-ins.
"""

from __future__ import annotations

import builtins
from collections.abc import Sequence
from typing import TYPE_CHECKING

if TYPE_CHECKING:
    from ._wire import ContractWire
    from .models import Contract

__all__ = [
    'AllocationRejectedError',
    'AmbiguousContractError',
    'CancelRejectedError',
    'ConnectionError',
    'ContractNotFoundError',
    'DecodeError',
    'FixOrderRejectedError',
    'GatewayError',
    'HttpStatusError',
    'IbkitError',
    'InvalidArgumentError',
    'LogonError',
    'MarketDataReroutedError',
    'NotConnectedError',
    'OAuthError',
    'OrderRejectedError',
    'RequestError',
    'TimeoutError',
    'TwsOrderRejectedError',
    'WebOrderRejectedError',
]


class IbkitError(Exception):
    """Base class of every ibkit error."""


class RequestError(IbkitError):
    """IB answered request ``reqId`` with error ``code``."""

    def __init__(self, reqId: int, code: int, message: str) -> None:
        super().__init__(reqId, code, message)
        self.reqId: int = reqId
        self.code: int = code
        self.message: str = message

    def __str__(self) -> str:
        return f'API error {self.code} for request {self.reqId}: {self.message}'


class ConnectionError(IbkitError, builtins.ConnectionError):
    """The connection is closed or could not be opened."""


class TimeoutError(IbkitError, builtins.TimeoutError):
    """An answer did not arrive in time."""


class InvalidArgumentError(IbkitError, ValueError):
    """An argument has the wrong form or value."""


class GatewayError(IbkitError):
    """The ibkit control API answered with error ``status``."""

    def __init__(self, status: int, message: str) -> None:
        super().__init__(status, message)
        self.status: int = status
        self.message: str = message

    def __str__(self) -> str:
        return f'The control API answered {self.status}: {self.message}'


class ContractNotFoundError(IbkitError, LookupError):
    """IB has no contract that matches ``contract`` (a short description
    such as ``'STK XYZ SMART USD'``)."""

    def __init__(self, message: str, contract: str) -> None:
        super().__init__(message)
        self.contract: str = contract


class AmbiguousContractError(IbkitError, LookupError):
    """``contract`` matches several contracts; ``candidates`` lists them.
    Pass one of them, or set more fields."""

    def __init__(
        self,
        message: str,
        contract: str,
        candidates: Sequence[Contract | ContractWire],
    ) -> None:
        # models imports this module, so import it here.
        from .models import Contract, from_wire

        super().__init__(message)
        self.contract: str = contract
        self.candidates: list[Contract] = [
            c if isinstance(c, Contract) else from_wire(Contract, c) for c in candidates
        ]


class MarketDataReroutedError(IbkitError):
    """TWS has no ``what`` (for example ``'market data'``) for the contract
    ``contract`` (a stock or forex CFD) and points to the underlying:
    request the data again for ``con_id`` at ``exchange``."""

    def __init__(
        self, message: str, what: str, contract: str, con_id: int, exchange: str
    ) -> None:
        super().__init__(message)
        self.what: str = what
        self.contract: str = contract
        self.con_id: int = con_id
        self.exchange: str = exchange


class OrderRejectedError(IbkitError):
    """IB rejected an order with error ``code``; ``reason`` is IB's text.
    ``TwsOrderRejectedError`` (TWS API, with ``order_id``) and
    ``FixOrderRejectedError`` (FIX, with ``cl_ord_id``) derive from it."""

    def __init__(self, code: int, reason: str, *args: object) -> None:
        # ``args`` are the arguments of a subclass, so that a copy (pickle,
        # copy) calls the subclass with them.
        super().__init__(*(args or (code, reason)))
        self.code: int = code
        self.reason: str = reason


class TwsOrderRejectedError(OrderRejectedError):
    """TWS rejected order ``order_id`` with error ``code``."""

    def __init__(self, order_id: int, code: int, reason: str) -> None:
        super().__init__(code, reason, order_id, code, reason)
        self.order_id: int = order_id

    def __str__(self) -> str:
        return (
            f'TWS rejected order {self.order_id} with error {self.code}: '
            f'{self.reason}. The order is not working; remove the cause and '
            'place a new order.'
        )


# ---- FIX ---------------------------------------------------------------------


class LogonError(ConnectionError):
    """IB's FIX gateway refused the logon, or no logon reply came in time."""


class NotConnectedError(ConnectionError):
    """The FIX session is not logged on now (it reconnects); send the
    request again when ``client.is_connected`` is true."""


class FixOrderRejectedError(OrderRejectedError):
    """IB rejected the FIX order ``cl_ord_id`` (39=8); ``code`` is
    OrdRejReason (103) and ``reason`` IB's text (58). ``ibkit.fix`` exports
    it as ``OrderRejectedError``."""

    def __init__(self, cl_ord_id: str, code: int, reason: str) -> None:
        super().__init__(code, reason, cl_ord_id, code, reason)
        self.cl_ord_id: str = cl_ord_id

    def __str__(self) -> str:
        return (
            f'IB rejected order {self.cl_ord_id} with reason {self.code}: '
            f'{self.reason}. The order is not working; remove the cause and '
            'place a new order.'
        )


class CancelRejectedError(IbkitError):
    """IB refused to ``request`` (``'modify'`` or ``'cancel'``) the FIX order
    ``cl_ord_id`` (35=9); ``code`` is CxlRejReason (102): 0 too late, 1
    unknown order, 2 broker option, 3 already pending. The order works on
    unchanged."""

    def __init__(self, cl_ord_id: str, request: str, code: int, reason: str) -> None:
        super().__init__(cl_ord_id, request, code, reason)
        self.cl_ord_id: str = cl_ord_id
        self.request: str = request
        self.code: int = code
        self.reason: str = reason

    def __str__(self) -> str:
        return (
            f'IB refused to {self.request} order {self.cl_ord_id} with reason '
            f'{self.code}: {self.reason}. The order works on as it was; read '
            'trade.status before you try again.'
        )


class AllocationRejectedError(IbkitError):
    """IB rejected the allocation ``alloc_id`` (87=1); ``code`` is
    AllocRejCode (88)."""

    def __init__(self, alloc_id: str, code: int, reason: str) -> None:
        super().__init__(alloc_id, code, reason)
        self.alloc_id: str = alloc_id
        self.code: int = code
        self.reason: str = reason

    def __str__(self) -> str:
        return (
            f'IB rejected allocation {self.alloc_id} with code {self.code}: '
            f'{self.reason}. Correct the allocation and send it again.'
        )


# ---- Web API -----------------------------------------------------------------


class HttpStatusError(IbkitError):
    """The Web API answered ``method url`` with HTTP ``status``; ``body`` is
    the answer as text."""

    def __init__(self, method: str, url: str, status: int, body: str) -> None:
        super().__init__(method, url, status, body)
        self.method: str = method
        self.url: str = url
        self.status: int = status
        self.body: str = body

    def __str__(self) -> str:
        return (
            f'{self.method} {self.url} answered HTTP {self.status}: {self.body[:500]}. '
            'Check the request against the error text; 401 means the session '
            'is not authenticated (log in, or start OAuth with web.auth).'
        )


class DecodeError(IbkitError):
    """The answer of ``method url`` does not have the form of ``type_name``;
    ``body`` is its start."""

    def __init__(
        self, message: str, method: str, url: str, type_name: str, body: str
    ) -> None:
        super().__init__(message)
        self.method: str = method
        self.url: str = url
        self.type_name: str = type_name
        self.body: str = body


class WebOrderRejectedError(IbkitError):
    """IBKR rejected a Web API order; ``reason`` is IBKR's text."""

    def __init__(self, reason: str) -> None:
        super().__init__(reason)
        self.reason: str = reason

    def __str__(self) -> str:
        return (
            f'IBKR rejected the order: {self.reason}. The order is not placed; '
            'remove the cause and place it again.'
        )


class OAuthError(IbkitError):
    """An OAuth 1.0a or 2.0 step failed: a key, a signature or IBKR's answer."""
