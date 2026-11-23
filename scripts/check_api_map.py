#!/usr/bin/env python3
"""Check that every official IBKR API feature has its place in ibkit's API.

Reads api-map/tws.toml (TWS API) and api-map/web.toml (Web API). For each row
with a method (status "api", and "deprecated" in web.toml), the target
`Type::method` must exist in:

- Rust: a `fn method` inside `impl Type` under crates/ibkit/src/client/ (TWS)
  or crates/ibkit-web/src/api/ (Web);
- Python: a `method` in classes `Type` and `AsyncType` under
  crates/ibkit-py/python/ibkit (TWS; not compat/ or web/) or
  crates/ibkit-py/python/ibkit/web/ (Web);
- TypeScript: a `method` (camelCase) in class `Type` under crates/ibkit-node/ts
  (TWS; not compat/ or web/) or crates/ibkit-node/ts/web/ (Web).

`Connect::option` is a keyword of Python `connect`/`connect_async` and a field
of the TypeScript `ConnectOptions`.

A request or callback row can name more targets in `targets = [...]` (a
one-shot call and its stream form), checked the same way.

`[[tws_callbacks]]` in api-map/tws.toml maps each callback of IB's EWrapper
to where a caller gets its data. An `api` target is a method, a struct field
or an enum variant of crates/ibkit/src/client (or of the wire types in
crates/ibkit-tws/src/types.rs). In the bindings a method is checked as above;
a field is a field of the Python dataclass (snake_case) and of the
TypeScript interface (camelCase) of that name; a variant is a Python class
`<Variant><Type>` (`LastTick`, `FillUpdate`) or member `UPPER_SNAKE` of
class `Type`, and a camelCase string of the TypeScript union or enum `Type`.

Reads api-map/fix.toml the same way for IB's FIX interface; see `check_fix`.

Usage:
  uv run scripts/check_api_map.py                 # list what is missing; exit 1 if anything is
  uv run scripts/check_api_map.py --map web       # only one map (tws, web or fix)
  uv run scripts/check_api_map.py --eclient <TWS API>/source/javaclient/com/ib/client/EClient.java
      # also check that tws.toml names every request of that official client
  uv run scripts/check_api_map.py --ewrapper <TWS API>/source/javaclient/com/ib/client/EWrapper.java
      # also check that tws.toml has a callback row for every EWrapper callback
  uv run scripts/check_api_map.py --openapi gw.json --openapi doc.json
      # also check that web.toml has a row for every operation of these
      # OpenAPI 3 or Swagger 2 documents
"""

from __future__ import annotations

import argparse
import ast
import json
import re
import sys
import tomllib
from dataclasses import dataclass
from enum import StrEnum
from pathlib import Path
from typing import TypedDict

ROOT = Path(__file__).resolve().parent.parent
RUST_DIR = ROOT / 'crates/ibkit/src/client'
PY_DIR = ROOT / 'crates/ibkit-py/python/ibkit'
TS_DIR = ROOT / 'crates/ibkit-node/ts'
WEB_RUST_DIR = ROOT / 'crates/ibkit-web/src/api'
WEB_PY_DIR = PY_DIR / 'web'
WEB_TS_DIR = TS_DIR / 'web'
# Directories that the TWS check does not read: the ib_async compatibility
# layer and the Web API classes, which reuse names such as Orders.
# The FIX and Web modules have their own Client, Orders, Trade, ...
NOT_TWS = {'compat', 'web', 'fix', 'fix.py', 'fix.ts', 'web.py', 'web.ts'}


class Status(StrEnum):
    API = 'api'
    CONNECT = 'connect'
    DEPRECATED = 'deprecated'
    INTERNAL = 'internal'
    UNSUPPORTED = 'unsupported'


class Map(StrEnum):
    TWS = 'tws'
    WEB = 'web'
    FIX = 'fix'


TWS_STATUSES = {Status.API, Status.CONNECT, Status.INTERNAL, Status.UNSUPPORTED}
WEB_STATUSES = {Status.API, Status.DEPRECATED, Status.INTERNAL, Status.UNSUPPORTED}
HTTP_METHODS = {'get', 'put', 'post', 'delete', 'patch', 'head', 'options', 'trace'}


class Kind(StrEnum):
    METHOD = 'method'
    FIELD = 'field'
    VARIANT = 'variant'


class Row(TypedDict, total=False):
    official: str
    status: str
    target: str
    targets: list[str]
    note: str


class WebRow(TypedDict, total=False):
    operation: str
    operation_id: str
    status: str
    target: str
    note: str
    handwritten: bool
    aliases: list[str]


class WsRow(TypedDict, total=False):
    topic: str
    status: str
    rust: str
    target: str
    note: str


@dataclass(frozen=True, slots=True)
class Sources:
    rust: dict[str, set[str]]
    python: dict[str, set[str]]
    python_connect: set[str]
    ts: dict[str, set[str]]
    ts_connect: set[str]


def camel(name: str) -> str:
    head, *rest = name.split('_')
    return head + ''.join(part.capitalize() for part in rest)


def block_after(text: str, start: int) -> str:
    """The text of the brace block that opens at or after `start`."""
    open_at = text.index('{', start)
    depth = 0
    for i in range(open_at, len(text)):
        if text[i] == '{':
            depth += 1
        elif text[i] == '}':
            depth -= 1
            if depth == 0:
                return text[open_at : i + 1]
    return text[open_at:]


def files(paths: list[Path], suffix: str) -> list[Path]:
    return [
        f
        for p in paths
        for f in (
            [p] if p.is_file() else sorted(p.rglob(f'*{suffix}')) if p.is_dir() else []
        )
    ]


def rust_members(paths: list[Path]) -> dict[str, dict[str, Kind]]:
    """Methods, struct fields and enum variants by type name."""
    found: dict[str, dict[str, Kind]] = {}
    for path in files(paths, '.rs'):
        text = path.read_text()
        for m in re.finditer(
            r'(?m)^impl(?:<[^>]*>)?\s+(?:[\w:]+\s+for\s+)?(?:\w+::)*(\w+)(?:<[^>]*>)?\s*\{',
            text,
        ):
            members = found.setdefault(m.group(1), {})
            for name in re.findall(r'\bfn\s+(\w+)', block_after(text, m.start())):
                members[name] = Kind.METHOD
        for m in re.finditer(r'(?m)^pub\s+struct\s+(\w+)(?:<[^>]*>)?\s*\{', text):
            members = found.setdefault(m.group(1), {})
            for name in re.findall(
                r'(?m)^\s*pub\s+(\w+)\s*:', block_after(text, m.start())
            ):
                members.setdefault(name, Kind.FIELD)
        for m in re.finditer(r'(?m)^pub\s+enum\s+(\w+)(?:<[^>]*>)?\s*\{', text):
            members = found.setdefault(m.group(1), {})
            for name in re.findall(
                r'(?m)^ {4}([A-Z]\w*)\b', block_after(text, m.start())
            ):
                members.setdefault(name, Kind.VARIANT)
    return found


def rust_methods(root: Path) -> dict[str, set[str]]:
    return {
        name: {m for m, kind in members.items() if kind == Kind.METHOD}
        for name, members in rust_members([root]).items()
    }


def python_sources(root: Path, skip: set[str]) -> tuple[dict[str, set[str]], set[str]]:
    classes: dict[str, set[str]] = {}
    connect: set[str] = set()
    for path in root.rglob('*.py') if root.is_dir() else []:
        if skip & set(path.relative_to(root).parts):
            continue
        tree = ast.parse(path.read_text())
        for node in ast.walk(tree):
            if isinstance(node, ast.ClassDef):
                names = classes.setdefault(node.name, set())
                for item in node.body:
                    if isinstance(item, (ast.FunctionDef, ast.AsyncFunctionDef)):
                        names.add(item.name)
                    elif isinstance(item, ast.AnnAssign) and isinstance(
                        item.target, ast.Name
                    ):
                        names.add(item.target.id)
            elif isinstance(
                node, (ast.FunctionDef, ast.AsyncFunctionDef)
            ) and node.name in ('connect', 'connect_async'):
                args = node.args
                connect.update(a.arg for a in [*args.args, *args.kwonlyargs])
    return classes, connect


def ts_sources(root: Path, skip: set[str]) -> tuple[dict[str, set[str]], set[str]]:
    classes: dict[str, set[str]] = {}
    connect: set[str] = set()
    member = re.compile(
        r'(?m)^\s*(?:(?:public|static|async|readonly|get|set)\s+)*\*?(\w+)\s*[?]?\s*[(<=:]'
    )
    for path in root.rglob('*.ts') if root.is_dir() else []:
        if skip & set(path.relative_to(root).parts):
            continue
        text = path.read_text()
        for m in re.finditer(r'\bclass\s+(\w+)[^{]*\{', text):
            classes.setdefault(m.group(1), set()).update(
                member.findall(block_after(text, m.start()))
            )
        for m in re.finditer(r'\binterface\s+ConnectOptions\b[^{]*\{', text):
            connect.update(member.findall(block_after(text, m.start())))
    return classes, connect


def missing_for(name: str, target: str, src: Sources) -> list[str]:
    if '::' not in target:
        return [f'{name}: a row with a method needs target = "Type::method"']
    type_name, method = target.split('::', 1)
    gaps: list[str] = []
    if method not in src.rust.get(type_name, set()):
        gaps.append(f'Rust {type_name}::{method}')
    if type_name == 'Connect':
        if method not in src.python_connect:
            gaps.append(f'Python connect({method}=...)')
        if camel(method) not in src.ts_connect:
            gaps.append(f'TypeScript ConnectOptions.{camel(method)}')
        return gaps
    for cls in (type_name, f'Async{type_name}'):
        if method not in src.python.get(cls, set()):
            gaps.append(f'Python {cls}.{method}')
    if camel(method) not in src.ts.get(type_name, set()):
        gaps.append(f'TypeScript {type_name}.{camel(method)}')
    return gaps


FIX_RUST = [ROOT / 'crates/ibkit-fix/src', ROOT / 'crates/ibkit-tws/src/types.rs']
# The FIX API in the bindings: a `fix` module (or package) next to the TWS one.
FIX_PY = [PY_DIR / 'fix.py', PY_DIR / 'fix']
FIX_TS = [TS_DIR / 'fix.ts', TS_DIR / 'fix']
# Types whose methods do I/O; the others are data and have no async twin.
FIX_HANDLES = {'Client', 'Orders', 'Trade', 'TradeUpdates', 'Allocations', 'Feed'}


def upper_snake(name: str) -> str:
    return re.sub(r'(?<=[a-z0-9])(?=[A-Z])', '_', name).upper()


def fix_rust_members() -> dict[str, set[str]]:
    """Methods, struct fields and enum variants by type name."""
    return {name: set(members) for name, members in rust_members(FIX_RUST).items()}


def fix_python_members() -> tuple[dict[str, set[str]], set[str]]:
    """Members by class, plus the module-level `connect`/`connect_async`
    keywords, of the FIX module. Names imported into it (an error class
    shared with the TWS API) count as classes without members."""
    classes: dict[str, set[str]] = {}
    connect: set[str] = set()
    for path in files(FIX_PY, '.py'):
        tree = ast.parse(path.read_text())
        for node in tree.body:
            if isinstance(
                node, (ast.FunctionDef, ast.AsyncFunctionDef)
            ) and node.name in ('connect', 'connect_async'):
                connect.update(a.arg for a in [*node.args.args, *node.args.kwonlyargs])
            elif isinstance(node, ast.ImportFrom):
                for alias in node.names:
                    classes.setdefault(alias.asname or alias.name, set())
        for node in ast.walk(tree):
            if isinstance(node, ast.ClassDef):
                names = classes.setdefault(node.name, set())
                for item in node.body:
                    if isinstance(item, (ast.FunctionDef, ast.AsyncFunctionDef)):
                        names.add(item.name)
                    elif isinstance(item, ast.AnnAssign) and isinstance(
                        item.target, ast.Name
                    ):
                        names.add(item.target.id)
                    elif isinstance(item, ast.Assign):
                        names.update(
                            t.id for t in item.targets if isinstance(t, ast.Name)
                        )
    return classes, connect


def ts_types(paths: list[Path]) -> tuple[dict[str, set[str]], set[str]]:
    """Members of classes, interfaces and enums, and the string literals of
    `type X = 'a' | 'b'` unions, by type name; names a file imports or
    re-exports count as types without members. Also the fields of
    `ConnectOptions`."""
    found: dict[str, set[str]] = {}
    connect: set[str] = set()
    member = re.compile(
        r'(?m)^\s*(?:(?:public|static|async|readonly|get|set)\s+)*\*?(\w+)\s*[?]?\s*[(<=:,]'
    )
    for path in paths:
        text = path.read_text()
        for m in re.finditer(r'\b(?:import|export)\s+(?:type\s+)?\{([^}]*)\}', text):
            for name in re.findall(r'(\w+)\s*(?:,|$)', m.group(1)):
                found.setdefault(name, set())
        for m in re.finditer(r'\b(?:class|interface|enum)\s+(\w+)[^{]*\{', text):
            names = found.setdefault(m.group(1), set())
            names.update(member.findall(block_after(text, m.start())))
            if m.group(1) == 'ConnectOptions':
                connect.update(names)
        # A union of string literals or of objects tagged by one, with either
        # quote style; the statement ends at a semicolon outside braces, a
        # blank line or the next export.
        for m in re.finditer(r'\btype\s+(\w+)\s*=', text):
            depth, end = 0, len(text)
            for i in range(m.end(), len(text)):
                c = text[i]
                depth += {'{': 1, '}': -1}.get(c, 0)
                if depth == 0 and (
                    c == ';'
                    or text.startswith('\n\n', i)
                    or text.startswith('\nexport', i)
                ):
                    end = i
                    break
            found.setdefault(m.group(1), set()).update(
                re.findall(r'[\'"](\w+)[\'"]', text[m.end() : end])
            )
    return found, connect


def fix_ts_members() -> tuple[dict[str, set[str]], set[str]]:
    """The types of the FIX module; see `ts_types`."""
    return ts_types(files(FIX_TS, '.ts'))


def fix_gaps(
    row: Row,
    rust: dict[str, set[str]],
    py: tuple[dict[str, set[str]], set[str]],
    ts: tuple[dict[str, set[str]], set[str]],
) -> list[str]:
    target = row.get('target', '')
    if '::' not in target:
        return ['status "api" needs target = "Type::member"']
    type_name, member = target.split('::', 1)
    gaps = (
        [] if member in rust.get(type_name, set()) else [f'Rust {type_name}::{member}']
    )
    (py_classes, py_connect), (ts_types, ts_connect) = py, ts
    if type_name == 'Connect':
        if member not in py_connect:
            gaps.append(f'Python fix connect({member}=...)')
        if camel(member) not in ts_connect:
            gaps.append(f'TypeScript fix ConnectOptions.{camel(member)}')
        return gaps
    if type_name == 'Error':
        # Error variants are exception classes, as OrderRejectedError of the
        # TWS API; the FIX module defines them or imports the shared ones.
        if f'{member}Error' not in py_classes:
            gaps.append(f'Python {member}Error')
        if f'{member}Error' not in ts_types:
            gaps.append(f'TypeScript {member}Error')
        return gaps
    # An enum variant is UPPER_SNAKE in a Python enum, and a camelCase string
    # in a TypeScript union; methods and fields keep their names.
    py_names = {member, upper_snake(member)} if member[0].isupper() else {member}
    ts_name = member[0].lower() + member[1:] if member[0].isupper() else camel(member)
    for cls in (
        [type_name, f'Async{type_name}'] if type_name in FIX_HANDLES else [type_name]
    ):
        if not py_names & py_classes.get(cls, set()):
            gaps.append(
                f'Python fix {cls}.{member if member[0].islower() else upper_snake(member)}'
            )
    if ts_name not in ts_types.get(type_name, set()):
        gaps.append(f'TypeScript fix {type_name}.{ts_name}')
    return gaps


def check_fix() -> tuple[list[str], int, int]:
    """Problems of api-map/fix.toml, its row count and its `api` row count."""
    rows: list[Row] = tomllib.loads((ROOT / 'api-map/fix.toml').read_text())['fix']
    rust, py, ts = fix_rust_members(), fix_python_members(), fix_ts_members()
    valid = {Status.API, Status.INTERNAL, Status.UNSUPPORTED}
    problems: list[str] = []
    seen: set[str] = set()
    for row in rows:
        official = row.get('official', '?')
        if official in seen:
            problems.append(
                f'FIX {official}: listed twice in api-map/fix.toml; keep one row'
            )
        seen.add(official)
        if row.get('status') not in valid:
            problems.append(
                f'FIX {official}: status {row.get("status")!r} is not one of {sorted(valid)}'
            )
        elif row['status'] == Status.API:
            problems += [
                f'FIX {official} -> {gap}' for gap in fix_gaps(row, rust, py, ts)
            ]
        elif not row.get('note'):
            problems.append(
                f'FIX {official}: status {row["status"]!r} needs a note that says why or when'
            )
    return (
        problems,
        len(rows),
        sum(1 for row in rows if row.get('status') == Status.API),
    )


# Where the callbacks of the new API live: the client, its `Error`, and the
# wire types it returns (Contract, ContractDetails, Execution, ...).
CALLBACK_RUST = [
    RUST_DIR,
    ROOT / 'crates/ibkit/src/ib.rs',
    ROOT / 'crates/ibkit-tws/src/types.rs',
]
# EWrapper callbacks whose ProtoBuf variant has another name.
EWRAPPER_ALIASES = {
    'accountDataEnd': 'accountDownloadEnd',
    'bondContractData': 'bondContractDetails',
    'contractData': 'contractDetails',
    'contractDataEnd': 'contractDetailsEnd',
    'marketDepthExchanges': 'mktDepthExchanges',
    'openOrdersEnd': 'openOrderEnd',
    'realTimeBarTick': 'realtimeBar',
    'rerouteMarketDataRequest': 'rerouteMktDataReq',
    'rerouteMarketDepthRequest': 'rerouteMktDepthReq',
    'secDefOptParameter': 'securityDefinitionOptionalParameter',
    'secDefOptParameterEnd': 'securityDefinitionOptionalParameterEnd',
    # One ProtoBuf message carries the three tick-by-tick callbacks.
    'tickByTickData': 'tickByTickAllLast',
    'updateMarketDepth': 'updateMktDepth',
    'updateMarketDepthL2': 'updateMktDepthL2',
    'verifyMessageApi': 'verifyMessageAPI',
}


def callback_gaps(
    target: str,
    rust: dict[str, dict[str, Kind]],
    src: Sources,
    ts_members: dict[str, set[str]],
) -> list[str]:
    """What the bindings miss of a callback target; see the module doc."""
    if '::' not in target:
        return ['status "api" needs target = "Type::member"']
    type_name, member = target.split('::', 1)
    kind = rust.get(type_name, {}).get(member)
    if kind is None:
        return [f'Rust {type_name}::{member}']
    if kind == Kind.METHOD:
        return missing_for(target, target, src)
    if type_name == 'Error':
        # Error variants are exception classes (RequestError, ...).
        return [
            f'{language} {member}Error'
            for language, names in (('Python', src.python), ('TypeScript', ts_members))
            if f'{member}Error' not in names
        ]
    if kind == Kind.FIELD:
        gaps = []
        if member not in src.python.get(type_name, set()):
            gaps.append(f'Python {type_name}.{member}')
        if camel(member) not in ts_members.get(type_name, set()):
            gaps.append(f'TypeScript {type_name}.{camel(member)}')
        return gaps
    last_word = re.findall(r'[A-Z][a-z0-9]*', type_name)[-1]
    gaps = []
    if not (
        {f'{member}{type_name}', f'{member}{last_word}'} & src.python.keys()
        or upper_snake(member) in src.python.get(type_name, set())
    ):
        gaps.append(
            f'Python {member}{last_word} (or {type_name}.{upper_snake(member)})'
        )
    ts_name = member[0].lower() + member[1:]
    if ts_name not in ts_members.get(type_name, set()):
        gaps.append(f'TypeScript {type_name} {ts_name!r}')
    return gaps


def check_tws(eclient: Path | None, ewrapper: Path | None) -> list[str]:
    tws_map = tomllib.loads((ROOT / 'api-map/tws.toml').read_text())
    rows: list[Row] = tws_map['tws']
    callbacks: list[Row] = tws_map.get('tws_callbacks', [])
    py_classes, py_connect = python_sources(PY_DIR, NOT_TWS)
    ts_classes, ts_connect = ts_sources(TS_DIR, NOT_TWS)
    src = Sources(
        rust_methods(RUST_DIR), py_classes, py_connect, ts_classes, ts_connect
    )

    problems: list[str] = []
    for row in rows:
        if row.get('status') not in TWS_STATUSES:
            problems.append(
                f'{row.get("official")}: status {row.get("status")!r} is not one of {sorted(TWS_STATUSES)}'
            )
        elif row['status'] == Status.API:
            problems += [
                f'{row["official"]} -> {gap}'
                for target in [row.get('target', ''), *row.get('targets', [])]
                for gap in missing_for(row['official'], target, src)
            ]
        elif not row.get('note'):
            problems.append(
                f'{row["official"]}: status {row["status"]!r} needs a note that says why or when'
            )

    callback_problems: list[str] = []
    rust = rust_members(CALLBACK_RUST)
    ts_members, _ = ts_types(
        [
            f
            for f in sorted(TS_DIR.rglob('*.ts'))
            if not NOT_TWS & set(f.relative_to(TS_DIR).parts)
        ]
    )
    valid = {Status.API, Status.INTERNAL, Status.UNSUPPORTED}
    seen: set[str] = set()
    for row in callbacks:
        official = row.get('official', '?')
        if official in seen:
            callback_problems.append(
                f'callback {official}: listed twice in api-map/tws.toml; keep one row'
            )
        seen.add(official)
        if row.get('status') not in valid:
            callback_problems.append(
                f'callback {official}: status {row.get("status")!r} is not one of {sorted(valid)}'
            )
        elif row['status'] == Status.API:
            callback_problems += [
                f'callback {official} -> {gap}'
                for target in [row.get('target', ''), *row.get('targets', [])]
                for gap in callback_gaps(target, rust, src, ts_members)
            ]
        elif not row.get('note'):
            callback_problems.append(
                f'callback {official}: status {row["status"]!r} needs a note that says how ibkit uses it or why not'
            )
    if ewrapper:
        official_callbacks: set[str] = set()
        for name in re.findall(r'(?m)^\s*void\s+(\w+)\s*\(', ewrapper.read_text()):
            name = name.removesuffix('ProtoBuf')
            official_callbacks.add(EWRAPPER_ALIASES.get(name, name))
        callback_problems += [
            f'callback {name}: in {ewrapper.name} but not in api-map/tws.toml; add a [[tws_callbacks]] row'
            for name in sorted(official_callbacks - seen)
        ]
        callback_problems += [
            f'callback {name}: in api-map/tws.toml but not in {ewrapper.name}'
            for name in sorted(seen - official_callbacks)
        ]

    if eclient:
        aliases = {
            'cancelMarketData': 'cancelMktData',
            'cancelMarketDepth': 'cancelMktDepth',
            'reqMarketData': 'reqMktData',
            'reqMarketDepth': 'reqMktDepth',
            'reqMarketDepthExchanges': 'reqMktDepthExchanges',
            'reqFA': 'requestFA',
            'reqContractData': 'reqContractDetails',
        }
        official: set[str] = set()
        for name in re.findall(
            r'(?m)^\s*public\s+(?:synchronized\s+)?void\s+(\w+)\s*\(',
            eclient.read_text(),
        ):
            name = name.removesuffix('ProtoBuf')
            official.add(aliases.get(name, name))
        mapped = {row['official'] for row in rows}
        problems += [
            f'{name}: in {eclient.name} but not in api-map/tws.toml'
            for name in sorted(official - mapped)
        ]
        problems += [
            f'{name}: in api-map/tws.toml but not in {eclient.name}'
            for name in sorted(mapped - official)
        ]

    api_rows = sum(1 for row in rows if row.get('status') == Status.API)
    print(
        f'tws: {len(rows)} official requests, {api_rows} in the API, {len(problems)} problems',
        file=sys.stderr,
    )
    api_callbacks = sum(1 for row in callbacks if row.get('status') == Status.API)
    print(
        f'tws callbacks: {len(callbacks)} official callbacks, {api_callbacks} in the API, {len(callback_problems)} problems',
        file=sys.stderr,
    )
    return problems + callback_problems


def spec_operations(path: Path) -> list[str]:
    """`METHOD path` of every operation of an OpenAPI 3 or Swagger 2 document,
    with a Swagger base path prepended and `:id` written as `{id}`."""
    doc = json.loads(path.read_text())
    swagger = 'swagger' in doc
    base = doc.get('basePath', '').rstrip('/') if swagger else ''
    return [
        f'{method.upper()} {base}{re.sub(r"/:(\w+)", r"/{\1}", p) if swagger else p}'
        for p, item in doc.get('paths', {}).items()
        for method in item
        if method in HTTP_METHODS
    ]


def check_web(specs: list[Path]) -> list[str]:
    rows: list[WebRow] = tomllib.loads((ROOT / 'api-map/web.toml').read_text())['web']
    py_classes, py_connect = python_sources(WEB_PY_DIR, set())
    ts_classes, ts_connect = ts_sources(WEB_TS_DIR, set())
    src = Sources(
        rust_methods(WEB_RUST_DIR), py_classes, py_connect, ts_classes, ts_connect
    )

    problems: list[str] = []
    seen_ops: set[str] = set()
    seen_targets: dict[str, str] = {}
    missing = {'Rust': 0, 'Python': 0, 'TypeScript': 0}
    for row in rows:
        op = row.get('operation', '')
        status = row.get('status')
        if op in seen_ops:
            problems.append(f'{op}: more than one row; keep one row per operation')
        seen_ops.add(op)
        if status not in WEB_STATUSES:
            problems.append(
                f'{op}: status {status!r} is not one of {sorted(WEB_STATUSES)}'
            )
            continue
        if status in (Status.API, Status.DEPRECATED):
            target = row.get('target', '')
            if target in seen_targets:
                problems.append(
                    f'{op}: target {target} is also the target of {seen_targets[target]}; give each operation its own method'
                )
            seen_targets[target] = op
            gaps = missing_for(op, target, src)
            for gap in gaps:
                language = gap.split(' ', 1)[0]
                missing[language] = missing.get(language, 0) + 1
            problems += [f'{op} -> {gap}' for gap in gaps]
        if status != Status.API and not row.get('note'):
            problems.append(
                f'{op}: status {status!r} needs a note that says why, where or what replaces it'
            )

    def template(key: str) -> str:
        method, path = key.split(' ', 1)
        return f'{method} {re.sub(r"\{[^}]*\}", lambda m: m.group(0).lower(), path)}'

    known = seen_ops | {alias for row in rows for alias in row.get('aliases', [])}
    templates = {template(op) for op in known}
    for spec in specs:
        for op in spec_operations(spec):
            # Exact first, then ignoring the case of path parameter names:
            # the Client Portal spec writes {replyid} for {replyId}.
            if op not in known and template(op) not in templates:
                problems.append(
                    f'{op}: in {spec.name} but not in api-map/web.toml; add a row'
                )

    methods = sum(
        1 for row in rows if row.get('status') in (Status.API, Status.DEPRECATED)
    )
    gaps = ', '.join(f'{lang} {n}' for lang, n in missing.items())
    print(
        f'web: {len(rows)} operations, {methods} with a method; missing methods: {gaps}; {len(problems)} problems',
        file=sys.stderr,
    )
    return problems


def check_web_ws() -> list[str]:
    """Problems of the `[[web_ws]]` rows of api-map/web.toml (WebSocket topics)."""
    rows: list[WsRow] = tomllib.loads((ROOT / 'api-map/web.toml').read_text()).get(
        'web_ws', []
    )
    topics_rs = (ROOT / 'crates/ibkit-web/src/ws.rs').read_text()
    py_classes, _ = python_sources(WEB_PY_DIR, set())
    ts_classes, _ = ts_sources(WEB_TS_DIR, set())
    # The message type is a TS interface, which ts_sources does not read.
    for path in WEB_TS_DIR.rglob('*.ts') if WEB_TS_DIR.is_dir() else []:
        text = path.read_text()
        for m in re.finditer(r'\binterface\s+(WebMessage)\b[^{]*\{', text):
            ts_classes.setdefault(m.group(1), set()).update(
                re.findall(r'(?m)^\s*(\w+)\s*\??:', block_after(text, m.start()))
            )
    problems: list[str] = []
    for row in rows:
        topic = row.get('topic', '?')
        rust = row.get('rust', '')
        if rust and not re.search(rf'\bpub fn {rust}\(', topics_rs):
            problems.append(f'ws {topic} -> Rust ibkit_web::ws::topics::{rust}')
        if row.get('status') == Status.API:
            type_name, _, member = row.get('target', '').partition('::')
            if not member:
                problems.append(
                    f'ws {topic}: status "api" needs target = "Type::member"'
                )
                continue
            classes = (
                [type_name]
                if type_name == 'WebMessage'
                else [type_name, f'Async{type_name}']
            )
            problems += [
                f'ws {topic} -> Python {cls}.{member}'
                for cls in classes
                if member not in py_classes.get(cls, set())
            ]
            if camel(member) not in ts_classes.get(type_name, set()):
                problems.append(f'ws {topic} -> TypeScript {type_name}.{camel(member)}')
        elif row.get('status') == Status.INTERNAL and not row.get('note'):
            problems.append(
                f'ws {topic}: status "internal" needs a note that says how ibkit uses it'
            )
    api = sum(1 for row in rows if row.get('status') == Status.API)
    print(
        f'web ws: {len(rows)} topics, {api} in the API, {len(problems)} problems',
        file=sys.stderr,
    )
    return problems


def main() -> int:
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    parser.add_argument(
        '--map',
        choices=[m.value for m in Map],
        help='check only this map (default: all)',
    )
    parser.add_argument(
        '--eclient', type=Path, help='EClient.java of the official TWS API download'
    )
    parser.add_argument(
        '--ewrapper',
        type=Path,
        help='EWrapper.java of the official TWS API download',
    )
    parser.add_argument(
        '--openapi',
        type=Path,
        action='append',
        default=[],
        help='an OpenAPI 3 or Swagger 2 document of the Web API (repeatable)',
    )
    args = parser.parse_args()

    problems: list[str] = []
    if args.map in (None, Map.TWS):
        problems += check_tws(args.eclient, args.ewrapper)
    if args.map in (None, Map.WEB):
        problems += check_web(args.openapi)
        problems += check_web_ws()
    if args.map in (None, Map.FIX):
        fix_problems, fix_rows, fix_api = check_fix()
        problems += fix_problems
        print(
            f'FIX: {fix_rows} features, {fix_api} in the API, {len(fix_problems)} problems',
            file=sys.stderr,
        )
    for problem in problems:
        print(problem)
    return 1 if problems else 0


if __name__ == '__main__':
    sys.exit(main())
