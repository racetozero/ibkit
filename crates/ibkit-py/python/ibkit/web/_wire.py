"""What the generated Web API methods share: the call into the extension,
query parameters, file answers and the session keep-alive."""

from __future__ import annotations

import base64
from collections.abc import Mapping
from dataclasses import dataclass
from types import TracebackType
from typing import Any, Literal, Self, TypedDict

from .. import _ibkit
from ..models import decode, wire

__all__ = ['AsyncNamespace', 'KeepAlive', 'Namespace', 'WebFile']


class Namespace:
    """A group of endpoints of the sync client."""

    def __init__(self, core: _ibkit.WebClientCore) -> None:
        self._core: _ibkit.WebClientCore = core

    def _call(self, op: str, args: list[Any]) -> Any:
        return self._core.call(op, args, True)


class AsyncNamespace:
    """A group of endpoints of the asyncio client."""

    def __init__(self, core: _ibkit.WebClientCore) -> None:
        self._core: _ibkit.WebClientCore = core

    async def _call(self, op: str, args: list[Any]) -> Any:
        return await self._core.call(op, args, False)


def query(values: Mapping[str, object]) -> dict[str, Any]:
    """The query parameters of a method: wire names to values, without the
    ones left ``None``."""
    return {k: wire(v) for k, v in values.items() if v is not None}


@dataclass(slots=True, frozen=True)
class WebFile:
    """An answer that is a file (a PDF statement, for example), not JSON."""

    content_type: str
    data: bytes


class _JsonDocument(TypedDict):
    type: Literal['json']
    value: Any


class _FileDocument(TypedDict):
    type: Literal['file']
    contentType: str
    bytes: str


def document(hint: Any, answer: _JsonDocument | _FileDocument) -> Any:
    """A document answer: the JSON as ``hint``, or a ``WebFile``."""
    if answer['type'] == 'file':
        return WebFile(answer['contentType'], base64.b64decode(answer['bytes']))
    return decode(hint, answer['value'], tws=False)


class KeepAlive:
    """Sends ``POST /tickle`` until it is closed (or its ``with`` block ends)."""

    def __init__(self, core: _ibkit.KeepAliveCore) -> None:
        self._core: _ibkit.KeepAliveCore = core

    def close(self) -> None:
        self._core.close()

    def __enter__(self) -> Self:
        return self

    def __exit__(
        self,
        exc_type: type[BaseException] | None,
        exc: BaseException | None,
        tb: TracebackType | None,
    ) -> None:
        self.close()
