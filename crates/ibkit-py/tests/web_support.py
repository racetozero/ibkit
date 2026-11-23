"""A local HTTP server that records requests, and Web API clients pointed at
it, as crates/ibkit-web/tests/support does for the Rust tests."""

from __future__ import annotations

import base64
import contextlib
import functools
import http.server
import json
import queue
import subprocess
import threading
from collections.abc import Callable
from dataclasses import dataclass, field
from typing import Any, NamedTuple
from urllib.parse import parse_qsl, urlsplit

from ibkit import web
from ibkit.errors import IbkitError

TOKEN = '{"access_token":"acc-1","expires_in":600}'


@dataclass
class Seen:
    method: str
    path: str
    query: list[tuple[str, str]]
    headers: dict[str, str]
    body: bytes

    def json(self) -> Any:
        """The body as JSON: a JWT body as its claims without ``iss``,
        ``iat`` and ``exp``, a form as an object of strings, an empty body as
        ``None``."""
        ctype = self.headers.get('content-type', '')
        text = self.body.decode()
        if not text:
            return None
        if ctype.startswith(('application/jwt', 'text/plain')):
            part = text.split('.')[1]
            claims = json.loads(base64.urlsafe_b64decode(part + '=' * (-len(part) % 4)))
            return {k: v for k, v in claims.items() if k not in ('iss', 'iat', 'exp')}
        if ctype.startswith('application/x-www-form-urlencoded'):
            return dict(parse_qsl(text, keep_blank_values=True))
        return json.loads(text)


@dataclass
class Server:
    """Answers the n-th request with ``replies[n]`` (content type and body;
    the last one repeats)."""

    replies: list[tuple[str, str]]
    status: int = 200
    seen: queue.Queue[Seen] = field(default_factory=queue.Queue)
    root: str = ''
    _http: http.server.ThreadingHTTPServer | None = None

    def start(self) -> Server:
        count = iter(range(1 << 30))
        server = self

        class Handler(http.server.BaseHTTPRequestHandler):
            def answer(self) -> None:
                n = next(count)
                body = self.rfile.read(int(self.headers.get('content-length', 0)))
                url = urlsplit(self.path)
                server.seen.put(
                    Seen(
                        self.command,
                        url.path,
                        parse_qsl(url.query, keep_blank_values=True),
                        {k.lower(): v for k, v in self.headers.items()},
                        body,
                    )
                )
                ctype, reply = server.replies[min(n, len(server.replies) - 1)]
                out = reply.encode()
                self.send_response(server.status)
                self.send_header('Content-Type', ctype)
                self.send_header('Content-Length', str(len(out)))
                self.end_headers()
                self.wfile.write(out)

            do_GET = do_POST = do_PUT = do_PATCH = do_DELETE = answer

            def log_message(self, format: str, *args: object) -> None:
                pass

        self._http = http.server.ThreadingHTTPServer(('127.0.0.1', 0), Handler)
        self.root = f'http://127.0.0.1:{self._http.server_port}'
        # A short poll interval: shutdown() waits for the next poll.
        threading.Thread(
            target=self._http.serve_forever, args=(0.01,), daemon=True
        ).start()
        return self

    def next(self) -> Seen:
        """The next request that is not an OAuth 2.0 token request."""
        while True:
            req = self.seen.get(timeout=5)
            if req.path != '/oauth2/api/v1/token':
                return req

    def stop(self) -> None:
        if self._http is not None:
            self._http.shutdown()


@functools.cache
def private_key_pem() -> str:
    """An RSA key for the OAuth 2.0 client assertion, made once."""
    return subprocess.run(
        ['openssl', 'genrsa', '1024'], capture_output=True, check=True, text=True
    ).stdout


def oauth2_config(root: str) -> web.OAuth2Config:
    return web.OAuth2Config(
        'client', 'kid', 'user1', private_key_pem(), '1.2.3.4', auth_url=root
    )


def gateway(root: str) -> web.Client:
    return web.connect(f'{root}/v1/api', pacing=False)


class Case(NamedTuple):
    """One case of api_table.rs: the call and the request it must send."""

    name: str
    setup: str
    call: Callable[[Any], Any]
    method: str
    path: str
    query: list[list[str]]
    body: Any


def _drain(server: Server) -> None:
    """Forget the requests of the OAuth session start that connect runs."""
    while not server.seen.empty():
        server.seen.get()


def _check(case: Case, server: Server) -> None:
    seen = server.next()
    assert (seen.method, seen.path) == (case.method, case.path)
    assert sorted(seen.query) == sorted((k, v) for k, v in case.query)
    assert seen.json() == case.body


def _server(case: Case) -> Server:
    reply = TOKEN if case.setup == 'oauth2' else '{}'
    return Server([('application/json', reply)]).start()


def check_sync(case: Case) -> None:
    server = _server(case)
    try:
        # The answer does not matter, the request does.
        oauth2 = oauth2_config(server.root) if case.setup == 'oauth2' else None
        client = web.connect(f'{server.root}/v1/api', oauth2=oauth2, pacing=False)
        _drain(server)
        with contextlib.suppress(IbkitError):
            case.call(client)
        _check(case, server)
    finally:
        server.stop()


async def check_async(case: Case) -> None:
    server = _server(case)
    try:
        oauth2 = oauth2_config(server.root) if case.setup == 'oauth2' else None
        client = await web.connect_async(
            f'{server.root}/v1/api', oauth2=oauth2, pacing=False
        )
        _drain(server)
        with contextlib.suppress(IbkitError):
            await case.call(client)
        _check(case, server)
    finally:
        server.stop()
