#!/usr/bin/env python3
"""Generate ibkit_web's typed Web API from IBKR's OpenAPI documents.

Reads api-map/web.toml and the two specs, and writes:

- crates/ibkit-web/src/api/generated/: `models.rs` (request and response
  types), `mod.rs` (one namespace struct per group and its accessor on
  `Client`) and one file of methods per namespace;
- crates/ibkit-web/tests/api_table.rs: one test per method that checks the
  HTTP method, path, query and body against the spec;
- crates/ibkit-web/tests/api_examples.rs: the spec's response examples,
  decoded into the generated types.

Usage:
  uv run scripts/gen_web_api.py                       # download both specs
  uv run scripts/gen_web_api.py --gw gw.json --cp cp.json

IBKR's spec files are not committed; only the generated code is.
"""

from __future__ import annotations

import argparse
import json
import re
import shutil
import subprocess
import sys
import tomllib
import urllib.request
from dataclasses import dataclass, field
from enum import StrEnum
from pathlib import Path
from typing import Any, TypedDict

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / 'crates/ibkit-web/src/api/generated'
TESTS = ROOT / 'crates/ibkit-web/tests'
GW_URL = 'https://api.ibkr.com/gw/api/v3/api-docs'
CP_URL = 'https://www.interactivebrokers.com/api/doc.json'
SCHEMA_PREFIXES = ('#/components/schemas/', '#/definitions/')
NOTE = 'x-ibkit-note'
# A property name that is an example key, not a field: an account id
# (`U1234567`, `U1234567.Core`) or a number. An object whose properties are
# all such names is a map from that key.
EXAMPLE_KEY = re.compile(r'[A-Z]{1,3}\d{4,}(\.\w+)?|\d+')
# Spec examples that contradict their schema in a way the generator does not
# correct, with the reason ibkit keeps the schema.
EXAMPLE_SKIPS = {
    (
        'GET /v1/api/iserver/account/{accountId}/alerts',
        'found-alerts',
    ): 'The example is one alert object; the schema and the server answer with a list of alerts.',
}


class Status(StrEnum):
    API = 'api'
    DEPRECATED = 'deprecated'
    INTERNAL = 'internal'
    UNSUPPORTED = 'unsupported'


class Kind(StrEnum):
    STRING = 'string'
    INT = 'int'
    FLOAT = 'float'
    BOOL = 'bool'
    ENUM = 'enum'
    STRUCT = 'struct'
    UNION = 'union'
    VEC = 'vec'
    MAP = 'map'
    VALUE = 'value'


class In(StrEnum):
    PATH = 'path'
    QUERY = 'query'
    HEADER = 'header'
    COOKIE = 'cookie'
    BODY = 'body'
    FORM = 'form'


class Route(StrEnum):
    SESSION = 'Session'
    GW = 'Gw'
    COMPLIANCE = 'Compliance'


class Returns(StrEnum):
    JSON = 'json'
    BYTES = 'bytes'
    DOCUMENT = 'document'


SCALARS = {Kind.STRING, Kind.INT, Kind.FLOAT, Kind.BOOL}
KEYWORDS = {
    'as',
    'break',
    'const',
    'continue',
    'else',
    'enum',
    'extern',
    'false',
    'fn',
    'for',
    'if',
    'impl',
    'in',
    'let',
    'loop',
    'match',
    'mod',
    'move',
    'mut',
    'pub',
    'ref',
    'return',
    'static',
    'struct',
    'trait',
    'true',
    'type',
    'unsafe',
    'use',
    'where',
    'while',
    'async',
    'await',
    'dyn',
    'abstract',
    'become',
    'box',
    'do',
    'final',
    'macro',
    'override',
    'priv',
    'typeof',
    'unsized',
    'virtual',
    'yield',
    'try',
    'gen',
}
UNRAW = {'crate', 'self', 'super', 'Self'}
RESERVED_TYPES = {
    'Result', 'Option', 'Vec', 'String', 'Value', 'Box', 'Default', 'Some', 'None', 'Ok', 'Err', 'Map',
    'BTreeMap', 'Client', 'Document', 'Error', 'Self',
}  # fmt: skip
# Names for structs merged from `oneOf` alternatives, by the sorted names of
# the alternatives; otherwise a merged struct is named after its first use.
MERGED_NAMES = {
    ('orderReplyMessage', 'orderSubmitSuccess'): 'OrderAnswer',
    ('advancedOrderReject', 'orderSubmitError'): 'OrderProblem',
    (
        'advancedOrderReject',
        'orderReplyNotFound',
        'orderSubmitError',
    ): 'OrderReplyProblem',
    ('orderCancelSuccess', 'orderSubmitError'): 'OrderCancelAnswer',
}
NAMESPACE_DOCS = {
    'Session': 'The brokerage session: status, start, validation and logout.',
    'Auth': 'OAuth 1.0a and OAuth 2.0 authentication and SSO browser sessions.',
    'Accounts': 'Tradable accounts, account switching and account summaries.',
    'Portfolio': 'Positions, balances, ledger and allocation of portfolio accounts.',
    'PortfolioAnalyst': 'PortfolioAnalyst performance, allocation and transaction history.',
    'Contracts': 'Contract search, details, rules, schedules and currency data.',
    'Market': 'Market data snapshots, historical bars and stream control.',
    'Orders': 'Placing, previewing, modifying and cancelling orders, and order history.',
    'Alerts': 'Price and condition alerts.',
    'Watchlists': 'Saved watchlists.',
    'Scanner': 'Market scanners.',
    'Notifications': 'FYI notifications, disclaimers and delivery settings.',
    'EventContracts': 'ForecastTrader event contracts.',
    'FaAllocation': 'Financial advisor allocation groups and presets.',
    'FaModels': 'Financial advisor model portfolios.',
    'Ccp': 'The CCP (beta) brokerage session and its orders.',
    'AccountManagement': 'Account Management: applications, account status, tasks, forms and enumerations.',
    'Banking': 'Account Management: bank instructions and cash and position transfers.',
    'Reports': 'Account Management: statements, tax documents and trade confirmations.',
    'Compliance': 'Pre-trade compliance restrictions.',
    'TaxVouchers': 'Third-party tax vouchers.',
    'Balances': 'Third-party cash balances.',
    'Echo': 'Echo endpoints that check the OAuth 2.0 security policies.',
}


class ExtraQuery(TypedDict, total=False):
    name: str
    type: str
    doc: str


class MapRow(TypedDict, total=False):
    operation: str
    operation_id: str
    status: str
    target: str
    note: str
    handwritten: bool
    extra_query: list[ExtraQuery]


class Param(TypedDict):
    name: str
    where: In
    required: bool
    schema: dict[str, Any] | None
    doc: str


class BodySpec(TypedDict):
    form: bool
    required: bool
    schema: dict[str, Any] | None


class MediaExample(TypedDict):
    status: str
    name: str
    value: Any


class Example(MediaExample):
    schema: int  # index into Op.json_schemas


class Op(TypedDict):
    method: str
    path: str
    summary: str
    description: str
    params: list[Param]
    body: BodySpec | None
    json_schemas: list[dict[str, Any]]
    returns: Returns
    examples: list[Example]


@dataclass(frozen=True)
class Ty:
    kind: Kind
    name: str = ''
    inner: Ty | None = None

    def rust(self, models: str = '') -> str:
        match self.kind:
            case Kind.STRING:
                return 'String'
            case Kind.INT:
                return 'i64'
            case Kind.FLOAT:
                return 'f64'
            case Kind.BOOL:
                return 'bool'
            case Kind.ENUM | Kind.STRUCT | Kind.UNION:
                return models + self.name
            case Kind.VEC:
                assert self.inner
                return f'Vec<{self.inner.rust(models)}>'
            case Kind.MAP:
                assert self.inner
                return f'std::collections::BTreeMap<String, {self.inner.rust(models)}>'
            case Kind.VALUE:
                return 'serde_json::Value'

    def lenient(self) -> bool:
        return self.kind in SCALARS or (
            self.kind == Kind.VEC
            and self.inner is not None
            and self.inner.kind in SCALARS
        )


VALUE = Ty(Kind.VALUE)
STRING = Ty(Kind.STRING)


@dataclass
class Field:
    wire: str
    rust: str
    ty: Ty
    required: bool
    doc: str


@dataclass
class StructDef:
    name: str
    fields: list[Field]
    doc: str
    query: bool = False


@dataclass
class EnumDef:
    name: str
    values: list[tuple[str, str]]
    doc: str


@dataclass
class UnionDef:
    name: str
    variants: list[tuple[str, Ty]]
    doc: str


Model = StructDef | EnumDef | UnionDef


# ---- names ---------------------------------------------------------------------


def pascal(name: str) -> str:
    out = ''.join(p[0].upper() + p[1:] for p in re.split(r'[^0-9A-Za-z]+', name) if p)
    return 'N' + out if out[:1].isdigit() else out


def variant_name(wire: str) -> str:
    tokens = [t for t in re.split(r'[^0-9A-Za-z]+', wire) if t]
    out = ''.join(
        t.capitalize() if t.isupper() or t.islower() else t[0].upper() + t[1:]
        for t in tokens
    )
    if not out:
        symbols = {
            '': 'Empty',
            '-': 'Minus',
            '+': 'Plus',
            '*': 'Star',
            '/': 'Slash',
            '=': 'Equals',
        }
        out = symbols.get(wire.strip(), 'Symbol')
    if out == 'Self':
        return 'SelfValue'
    return 'V' + out if out[0].isdigit() else out


def snake(name: str) -> str:
    s = re.sub(r'(?<=[a-z0-9])(?=[A-Z])|(?<=[A-Z])(?=[A-Z][a-z])', '_', name)
    s = re.sub(r'[^0-9A-Za-z]+', '_', s).strip('_').lower()
    s = re.sub(r'_+', '_', s) or 'value'
    return 'field_' + s if s[0].isdigit() else s


def ident(name: str) -> str:
    if name in UNRAW:
        return name + '_'
    return 'r#' + name if name in KEYWORDS else name


def bare(rust_ident: str) -> str:
    return rust_ident.removeprefix('r#')


def unique(name: str, taken: set[str]) -> str:
    out, n = name, 2
    while out in taken:
        out, n = f'{name}{n}', n + 1
    taken.add(out)
    return out


def doc_text(*parts: str | None, limit: int = 400) -> str:
    """One line of Markdown for a doc comment from the spec's descriptions."""
    text = ' '.join(p for p in parts if p)
    text = re.sub(
        r'<br\s*/?>|</?(p|li|ul|ol|b|i|code|pre|strong|em|a)[^>]*>',
        ' ',
        text,
        flags=re.IGNORECASE,
    )
    text = text.split('\n\n')[0] if '\n\n' in text.strip() else text
    text = re.sub(r'\s+', ' ', text).strip()
    if len(text) > limit:
        cut = text.rfind('. ', 0, limit)
        text = text[: cut + 1] if cut > 80 else text[:limit].rstrip() + '...'
    return re.sub(r'([\[\]<>`])', r'\\\1', text)


def doc_lines(text: str, indent: str = '') -> list[str]:
    return [f'{indent}/// {text}'] if text else []


def rust_str(s: str) -> str:
    return json.dumps(s, ensure_ascii=False)


# ---- spec loading --------------------------------------------------------------


def load(source: str) -> dict[str, Any]:
    if source.startswith(('http://', 'https://')):
        req = urllib.request.Request(source, headers={'User-Agent': 'ibkit-gen'})
        with urllib.request.urlopen(req, timeout=60) as resp:
            return json.loads(resp.read())
    return json.loads(Path(source).read_text())


class Specs:
    def __init__(self, gw: dict[str, Any], cp: dict[str, Any]) -> None:
        self.gw, self.cp = gw, cp
        self.ops: dict[str, Op] = {}
        for path, item in gw['paths'].items():
            shared = item.get('parameters', [])
            for method, op in item.items():
                if method != 'parameters':
                    self.ops[f'{method.upper()} {path}'] = self.gw_op(
                        method, path, op, shared
                    )
        base = cp.get('basePath', '/v1/api').rstrip('/')
        for path, item in cp['paths'].items():
            full = base + re.sub(r':(\w+)', r'{\1}', path)
            for method, op in item.items():
                key = f'{method.upper()} {full}'
                if method != 'parameters' and key not in self.ops:
                    self.ops[key] = self.cp_op(method, full, op)

    def resolve(self, ref: str) -> Any:
        doc = self.cp if ref.startswith('#/definitions/') else self.gw
        node: Any = doc
        for part in ref[2:].split('/'):
            node = node[part.replace('~1', '/').replace('~0', '~')]
        return node

    def deref(self, obj: Any) -> Any:
        while (
            isinstance(obj, dict)
            and '$ref' in obj
            and not obj['$ref'].startswith(SCHEMA_PREFIXES)
        ):
            obj = self.resolve(obj['$ref'])
        return obj

    def gw_op(
        self, method: str, path: str, op: dict[str, Any], shared: list[Any]
    ) -> Op:
        params: list[Param] = []
        for raw in [*shared, *op.get('parameters', [])]:
            p = self.deref(raw)
            schema = p.get('schema') or (
                p.get('content', {}).get('application/json', {}).get('schema')
            )
            params.append(
                Param(
                    name=p['name'],
                    where=In(p['in']),
                    required=bool(p.get('required')),
                    schema=schema,
                    doc=doc_text(
                        p.get('description') or (schema or {}).get('description')
                    ),
                )
            )
        body: BodySpec | None = None
        if 'requestBody' in op:
            request_body = self.deref(op['requestBody'])
            content = request_body.get('content', {})
            required = bool(request_body.get('required'))
            if 'application/x-www-form-urlencoded' in content:
                body = BodySpec(
                    form=True,
                    required=required,
                    schema=content['application/x-www-form-urlencoded'].get('schema'),
                )
            elif content:
                # application/json, application/jwt and text/plain all carry a
                # JSON object; ibkit signs it as a JWT where the route needs it.
                first = next(
                    (v for k, v in content.items() if 'json' in k),
                    next(iter(content.values())),
                )
                body = BodySpec(
                    form=False, required=required, schema=first.get('schema')
                )
        schemas: list[dict[str, Any]] = []
        examples: list[Example] = []
        binary = False
        for status, raw in sorted(op.get('responses', {}).items()):
            if not status.startswith('2'):
                continue
            for ctype, media in self.deref(raw).get('content', {}).items():
                if 'json' in ctype:
                    if media.get('schema') and media['schema'] not in schemas:
                        schemas.append(media['schema'])
                    if media.get('schema'):
                        index = schemas.index(media['schema'])
                        examples += [
                            Example(**e, schema=index)
                            for e in self.examples(status, media)
                        ]
                elif any(k in ctype for k in ('pdf', 'octet-stream', 'zip')):
                    binary = True
        returns = (
            Returns.DOCUMENT
            if binary and schemas
            else Returns.BYTES
            if binary
            else Returns.JSON
        )
        return Op(
            method=method.upper(),
            path=path,
            summary=op.get('summary', ''),
            description=op.get('description', ''),
            params=params,
            body=body,
            json_schemas=schemas,
            returns=returns,
            examples=examples,
        )

    def examples(self, status: str, media: dict[str, Any]) -> list[MediaExample]:
        found: list[MediaExample] = []
        named = media.get('examples', {})
        example = media.get('example')
        # IBKR sometimes puts a map of named examples under `example`.
        if (
            isinstance(example, dict)
            and example
            and all(isinstance(v, dict) and 'value' in v for v in example.values())
        ):
            named, example = {**named, **example}, None
        if example is not None:
            found.append(MediaExample(status=status, name='example', value=example))
        for name, ex in named.items():
            ex = self.deref(ex)
            if 'value' in ex:
                found.append(MediaExample(status=status, name=name, value=ex['value']))
        return found

    def cp_op(self, method: str, path: str, op: dict[str, Any]) -> Op:
        params: list[Param] = []
        form: dict[str, Any] = {'type': 'object', 'properties': {}, 'required': []}
        body: BodySpec | None = None
        for p in op.get('parameters', []):
            if p['in'] == 'body':
                body = BodySpec(
                    form=False, required=bool(p.get('required')), schema=p.get('schema')
                )
                continue
            schema = {k: p[k] for k in ('type', 'enum', 'items', 'format') if k in p}
            if p['in'] == 'formData':
                form['properties'][p['name']] = {
                    **schema,
                    'description': p.get('description', ''),
                }
                if p.get('required'):
                    form['required'].append(p['name'])
                continue
            params.append(
                Param(
                    name=p['name'],
                    where=In(p['in']),
                    required=bool(p.get('required')),
                    schema=schema,
                    doc=doc_text(p.get('description')),
                )
            )
        if form['properties']:
            body = BodySpec(form=True, required=bool(form['required']), schema=form)
        schemas = [
            r['schema']
            for s, r in sorted(op.get('responses', {}).items())
            if s.startswith('2') and r.get('schema')
        ]
        return Op(
            method=method.upper(),
            path=path,
            summary=op.get('summary', ''),
            description=op.get('description', ''),
            params=params,
            body=body,
            json_schemas=schemas,
            returns=Returns.JSON,
            examples=[],
        )


# ---- types ---------------------------------------------------------------------


class Types:
    def __init__(self, specs: Specs) -> None:
        self.specs = specs
        self.models: dict[str, Model] = {}
        self.taken: set[str] = set(RESERVED_TYPES)
        self.by_ref: dict[str, Ty] = {}
        self.ref_names: dict[str, str] = {}
        self.enums: dict[tuple[str, tuple[str, ...]], Ty] = {}
        self.merged: dict[tuple[str, ...], Ty] = {}
        gw_names = {
            pascal(n) for n in specs.gw.get('components', {}).get('schemas', {})
        }
        for n in specs.gw.get('components', {}).get('schemas', {}):
            self.ref_names[f'#/components/schemas/{n}'] = unique(pascal(n), self.taken)
        for n in specs.cp.get('definitions', {}):
            name = pascal(n)
            self.ref_names[f'#/definitions/{n}'] = unique(
                'Cp' + name if name in gw_names else name, self.taken
            )
        self.reserved = set(self.ref_names.values())

    def reconcile(self, holder: dict[Any, Any], key: Any, value: Any) -> None:
        """Change the schema at `holder[key]` where the spec's own example
        contradicts it: an integer with a fraction becomes a number, a number
        or boolean given as a word becomes a string, and an object given as a
        list becomes a list. The field doc says what changed."""
        s = holder[key]
        if not isinstance(s, dict):
            return
        target = s
        while '$ref' in target:
            target = self.specs.resolve(target['$ref'])
        plain_object = self.props_of(target) and not any(
            x.get('type') == 'array' or 'oneOf' in x or 'anyOf' in x
            for x in self.parts(target)
        )
        if (
            isinstance(value, list)
            and value
            and all(isinstance(v, dict) for v in value)
            and plain_object
        ):
            holder[key] = target = {
                'type': 'array',
                'items': s,
                NOTE: 'The spec gives one object; its example has a list.',
            }
        if isinstance(value, list):
            for x in self.parts(target):
                if x.get('type') == 'array' and isinstance(x.get('items'), dict):
                    for v in value:
                        self.reconcile(x, 'items', v)
            return
        if isinstance(value, dict):
            for k, v in value.items():
                owners = [props for props in self.props_of(target) if k in props]
                for props in owners:
                    self.reconcile(props, k, v)
                if not owners:
                    for x in self.parts(target):
                        if isinstance(x.get('additionalProperties'), dict):
                            self.reconcile(x, 'additionalProperties', v)
            return
        declared = target.get('type')
        if (
            declared == 'integer'
            and isinstance(value, float)
            and not value.is_integer()
        ):
            target['type'] = 'number'
            target[NOTE] = f'The spec says integer; its example has {value}.'
        elif (
            declared in ('integer', 'number')
            and isinstance(value, str)
            and value.strip()
        ):
            try:
                float(value)
            except ValueError:
                target['type'] = 'string'
                target.pop('format', None)
                target[NOTE] = (
                    f'The spec says {declared}; its example has {json.dumps(value)}.'
                )

    def parts(self, s: dict[str, Any]) -> list[dict[str, Any]]:
        """`s` and every schema it combines with allOf, oneOf or anyOf."""
        out: list[dict[str, Any]] = []
        stack = [s]
        while stack:
            x = stack.pop()
            while '$ref' in x:
                x = self.specs.resolve(x['$ref'])
            out.append(x)
            stack += [*x.get('allOf', []), *x.get('oneOf', []), *x.get('anyOf', [])]
        return out

    def props_of(self, s: dict[str, Any]) -> list[dict[str, Any]]:
        return [
            x['properties']
            for x in self.parts(s)
            if isinstance(x.get('properties'), dict)
        ]

    def name_for(self, hint: str) -> str:
        return unique(pascal(hint), self.taken)

    def flat(self, schema: Any) -> dict[str, Any]:
        """The schema with `$ref` followed and `allOf` merged into one object."""
        s = schema or {}
        while '$ref' in s:
            s = self.specs.resolve(s['$ref'])
        if 'allOf' not in s:
            return s
        merged: dict[str, Any] = {k: v for k, v in s.items() if k != 'allOf'}
        merged.setdefault('type', 'object')
        props: dict[str, Any] = dict(merged.get('properties', {}))
        required: list[str] = list(merged.get('required', []))
        for part in s['allOf']:
            f = self.flat(part)
            props.update(f.get('properties', {}))
            required += f.get('required', [])
            for key in ('oneOf', 'anyOf', 'additionalProperties', 'description'):
                if key in f and key not in merged:
                    merged[key] = f[key]
        merged['properties'], merged['required'] = props, required
        return merged

    def ty(self, schema: Any, hint: str, request: bool = False) -> Ty:
        if not schema:
            return VALUE
        ref = schema.get('$ref')
        if ref:
            return self.ref_ty(ref, request)
        # `allOf: [{description}, {$ref}]` only describes the referenced type.
        refs = [p for p in schema.get('allOf', []) if '$ref' in p]
        rest = [p for p in schema.get('allOf', []) if '$ref' not in p]
        if len(refs) == 1 and not any(
            k in p
            for p in rest
            for k in ('properties', 'required', 'oneOf', 'anyOf', 'items', 'enum')
        ):
            return self.ref_ty(refs[0]['$ref'], request)
        s = self.flat(schema)
        alts = s.get('oneOf') or s.get('anyOf')
        if alts:
            return self.union_ty(s, alts, hint, request)
        t = s.get('type')
        if isinstance(t, list):
            t = next((x for x in t if x != 'null'), None)
        if t == 'array':
            items = self.flat(s.get('items'))
            # Items given as an object with the one property "0" (the
            # index) are lists of that property's type.
            if items.get('type') in ('object', None) and list(
                items.get('properties') or {}
            ) == ['0']:
                return Ty(
                    Kind.VEC,
                    inner=self.ty(items['properties']['0'], hint + 'Item', request),
                )
            return Ty(Kind.VEC, inner=self.ty(s.get('items'), hint + 'Item', request))
        values = [v for v in s.get('enum', []) if isinstance(v, str)]
        if values and t in ('string', None):
            return self.enum_ty(values, hint, s.get('description', ''))
        if t == 'string':
            return STRING
        if t == 'integer':
            return Ty(Kind.INT)
        if t == 'number':
            return Ty(Kind.FLOAT)
        if t == 'boolean':
            return Ty(Kind.BOOL)
        if self.example_keyed(s):
            value = next(iter(s['properties'].values()))
            return Ty(Kind.MAP, inner=self.ty(value, hint + 'Value', request))
        if s.get('properties'):
            name = self.name_for(hint)
            return self.struct(name, s, request)
        extra = s.get('additionalProperties')
        if isinstance(extra, dict) and extra:
            return Ty(Kind.MAP, inner=self.ty(extra, hint + 'Value', request))
        if extra is True or (isinstance(extra, dict) and not extra):
            return Ty(Kind.MAP, inner=VALUE)
        return VALUE

    def ref_ty(self, ref: str, request: bool) -> Ty:
        if ref in self.by_ref:
            return self.by_ref[ref]
        name = self.ref_names[ref]
        s = self.flat(self.specs.resolve(ref))
        if (
            s.get('properties')
            and not (s.get('oneOf') or s.get('anyOf'))
            and not self.example_keyed(s)
        ):
            ty = Ty(Kind.STRUCT, name)
            self.by_ref[ref] = ty
            self.struct(name, s, request)
            return ty
        # Arrays, scalars, maps and unions take the component name for the
        # type they produce.
        self.taken.discard(name)
        ty = self.ty({k: v for k, v in s.items()}, name, request)
        self.by_ref[ref] = ty
        return ty

    def example_keyed(self, s: dict[str, Any]) -> bool:
        """True for an object whose property names are all example keys."""
        props = s.get('properties')
        return (
            isinstance(props, dict)
            and bool(props)
            and s.get('type') in ('object', None)
            and all(EXAMPLE_KEY.fullmatch(k) for k in props)
        )

    def fields(self, s: dict[str, Any], owner: str, request: bool) -> list[Field]:
        taken = {'extra'}
        required = set(s.get('required', []))
        out: list[Field] = []
        props = s.get('properties', {})

        # Sibling fields with the same inline object (the portfolio summary
        # repeats one for each of its keys) share one struct.
        def shape(x: Any) -> Any:
            if isinstance(x, dict):
                return {
                    k: shape(v)
                    for k, v in x.items()
                    if k not in ('description', 'example', 'examples', 'title')
                }
            return [shape(v) for v in x] if isinstance(x, list) else x

        dumps = {
            w: json.dumps(shape(p), sort_keys=True)
            for w, p in props.items()
            if isinstance(p, dict) and p.get('properties')
        }
        repeated = {d for d in dumps.values() if list(dumps.values()).count(d) > 1}
        shared: dict[str, Ty] = {}
        for wire, prop in props.items():
            dump = dumps.get(wire, '')
            if dump in repeated:
                ty = shared.get(dump) or shared.setdefault(
                    dump, self.ty(prop, owner + 'Value', request)
                )
            else:
                ty = self.ty(prop, owner + pascal(wire), request)
            prop_flat = self.flat(prop) if isinstance(prop, dict) else {}
            nullable = bool(prop_flat.get('nullable'))
            doc = doc_text(
                (prop or {}).get('description') or prop_flat.get('description'),
                prop_flat.get(NOTE) or (prop or {}).get(NOTE),
            )
            out.append(
                Field(
                    wire,
                    ident(unique(snake(wire), taken)),
                    ty,
                    wire in required and not nullable,
                    doc,
                )
            )
        return out

    def struct(self, name: str, s: dict[str, Any], request: bool) -> Ty:
        ty = Ty(Kind.STRUCT, name)
        self.models[name] = StructDef(name, [], doc_text(s.get('description')))
        fields = self.fields(s, name, request)
        model = self.models[name]
        assert isinstance(model, StructDef)
        model.fields = fields
        return ty

    def enum_ty(self, values: list[str], hint: str, description: str) -> Ty:
        values = list(dict.fromkeys(values))
        key = (pascal(hint), tuple(values))
        if key in self.enums:
            return self.enums[key]
        name = self.name_for(hint)
        taken: set[str] = {'Other'}
        variants = [(unique(variant_name(v), taken), v) for v in values]
        self.models[name] = EnumDef(name, variants, doc_text(description))
        self.enums[key] = Ty(Kind.ENUM, name)
        return self.enums[key]

    def union_ty(
        self, base: dict[str, Any], alts: list[Any], hint: str, request: bool
    ) -> Ty:
        # Alternatives that only list required fields constrain the base
        # object; they add no type.
        real = [
            a
            for a in alts
            if any(
                k in a for k in ('$ref', 'type', 'properties', 'items', 'allOf', 'enum')
            )
        ]
        own = {k: v for k, v in base.items() if k not in ('oneOf', 'anyOf')}
        if own.get('properties'):
            real.append(own)
        if len(real) == 1:
            return self.ty(real[0], hint, request)
        flats = [self.flat(a) for a in real]
        kinds = [
            'array'
            if f.get('type') == 'array'
            else 'object'
            if f.get('properties') or f.get('type') == 'object'
            else 'scalar'
            for f in flats
        ]
        if 'scalar' in kinds or not real:
            return VALUE
        if request and all('$ref' in a for a in real) and set(kinds) == {'object'}:
            name = self.name_for(hint)
            taken: set[str] = set()
            variants = [
                (
                    unique(self.ref_names[a['$ref']], taken),
                    self.ref_ty(a['$ref'], request),
                )
                for a in real
            ]
            self.models[name] = UnionDef(
                name, variants, doc_text(base.get('description'))
            )
            return Ty(Kind.UNION, name)
        objects = [a for a, k in zip(real, kinds) if k == 'object']
        arrays = [
            self.flat(a).get('items') for a, k in zip(real, kinds) if k == 'array'
        ]
        array_refs = tuple(
            sorted(
                a['$ref'].rsplit('/', 1)[1]
                for a, k in zip(real, kinds)
                if k == 'array' and '$ref' in a
            )
        )
        if objects and arrays:
            name = self.name_for(hint)
            item = self.merge(arrays, name + 'Item', request, array_refs)
            obj = self.merge(objects, name + 'Object', request)
            self.models[name] = UnionDef(
                name,
                [('List', Ty(Kind.VEC, inner=item)), ('Object', obj)],
                doc_text(base.get('description')),
            )
            return Ty(Kind.UNION, name)
        if arrays:
            return Ty(
                Kind.VEC, inner=self.merge(arrays, hint + 'Item', request, array_refs)
            )
        return self.merge(objects, hint, request)

    def merge(
        self, schemas: list[Any], hint: str, request: bool, refs: tuple[str, ...] = ()
    ) -> Ty:
        """One struct with the fields of every alternative, all optional."""
        if len(schemas) == 1:
            return self.ty(schemas[0], hint, request)
        key = tuple(sorted(json.dumps(s, sort_keys=True) for s in schemas))
        if key in self.merged:
            return self.merged[key]
        refs = refs or tuple(
            sorted(s['$ref'].rsplit('/', 1)[1] for s in schemas if s and '$ref' in s)
        )
        name = self.name_for(MERGED_NAMES.get(refs, hint))
        self.models[name] = StructDef(name, [], '')
        by_wire: dict[str, Field] = {}
        for s in schemas:
            if s and '$ref' in s:
                ty = self.ref_ty(s['$ref'], request)
                model = self.models.get(ty.name)
                fields = (
                    model.fields
                    if isinstance(model, StructDef) and ty.kind == Kind.STRUCT
                    else []
                )
            else:
                fields = self.fields(self.flat(s), name, request)
            for f in fields:
                if f.wire in by_wire and by_wire[f.wire].ty != f.ty:
                    by_wire[f.wire] = Field(
                        f.wire, by_wire[f.wire].rust, VALUE, False, by_wire[f.wire].doc
                    )
                elif f.wire not in by_wire:
                    by_wire[f.wire] = Field(f.wire, f.rust, f.ty, False, f.doc)
        model = self.models[name]
        assert isinstance(model, StructDef)
        taken: set[str] = {'extra'}
        model.fields = [
            Field(f.wire, ident(unique(bare(f.rust), taken)), f.ty, False, f.doc)
            for f in by_wire.values()
        ]
        self.merged[key] = Ty(Kind.STRUCT, name)
        return self.merged[key]


# ---- methods ---------------------------------------------------------------------


@dataclass
class Arg:
    rust: str
    wire: str
    ty: Ty
    required: bool
    where: In


@dataclass
class Method:
    row: MapRow
    op: Op
    namespace: str
    name: str
    route: Route
    rel_path: str
    path_args: list[Arg]
    query_args: list[Arg]
    query_struct: StructDef | None
    body_args: list[Arg]
    body_ty: Ty | None
    form: bool
    result: Ty
    examples: list[Example] = field(default_factory=list)


def param_ty(types: Types, schema: Any, hint: str) -> Ty:
    """The type of a path or query parameter. An untyped parameter is a
    string, and so is a one-value enum: the Client Portal spec uses those for
    a format (`conid@exchange:instrType`), not for a constant."""
    if not (
        schema
        and any(
            k in schema for k in ('$ref', 'type', 'enum', 'items', 'allOf', 'oneOf')
        )
    ):
        return STRING
    if len(schema.get('enum', [])) == 1:
        return STRING
    ty = types.ty(schema, hint)
    return STRING if ty == VALUE and not schema.get('$ref') else ty


def build_method(types: Types, row: MapRow, op: Op) -> Method:
    namespace, name = row['target'].split('::')
    stem = namespace + pascal(name)
    path = op['path']
    if path.startswith('/v1/api/'):
        route, rel = Route.SESSION, path.removeprefix('/v1/api/')
    elif path.startswith('/gw/api/v1/restrictions'):
        route, rel = Route.COMPLIANCE, path[1:]
    else:
        route, rel = Route.GW, path[1:]
    taken: set[str] = (
        {'master_account', 'query', 'body'}
        if route == Route.COMPLIANCE
        else {'query', 'body'}
    )
    by_name = {p['name']: p for p in op['params']}
    path_args: list[Arg] = []
    for pname in re.findall(r'\{(\w+)\}', rel):
        p = by_name.get(pname) or next(
            (q for q in op['params'] if q['name'].lower() == pname.lower()), None
        )
        ty = param_ty(types, p['schema'] if p else None, stem + pascal(pname))
        path_args.append(
            Arg(ident(unique(snake(pname), taken)), pname, ty, True, In.PATH)
        )
    # Authorization headers belong to the route; X-Request-ID is an optional
    # correlation id that ibkit does not send.
    query = [p for p in op['params'] if p['where'] == In.QUERY]
    # Query parameters that IBKR accepts and the spec does not list.
    query += [
        Param(
            name=e['name'],
            where=In.QUERY,
            required=False,
            schema={'type': e.get('type', 'string')},
            doc=doc_text(e.get('doc')),
        )
        for e in row.get('extra_query', [])
    ]
    query_args: list[Arg] = []
    query_struct: StructDef | None = None
    if len(query) > 2:
        sname = types.name_for(stem + 'Query')
        qtaken: set[str] = {'extra'}
        fields = [
            Field(
                p['name'],
                ident(unique(snake(p['name']), qtaken)),
                param_ty(types, p['schema'], stem + pascal(p['name'])),
                p['required'],
                p['doc'],
            )
            for p in query
        ]
        query_struct = StructDef(
            sname, fields, f'Query parameters of `{op["method"]} {path}`.', query=True
        )
        types.models[sname] = query_struct
    else:
        for p in query:
            ty = param_ty(types, p['schema'], stem + pascal(p['name']))
            query_args.append(
                Arg(
                    ident(unique(snake(p['name']), taken)),
                    p['name'],
                    ty,
                    p['required'],
                    In.QUERY,
                )
            )
    body_args: list[Arg] = []
    body_ty: Ty | None = None
    form = False
    if op['body'] is not None:
        form = op['body']['form']
        schema = op['body']['schema']
        flat = types.flat(schema) if schema else {}
        props = flat.get('properties', {})
        if route != Route.SESSION:
            # ibkit sets the registered JWT claims of a signed body.
            props = {k: v for k, v in props.items() if k not in ('iss', 'iat', 'exp')}
            flat = {**flat, 'properties': props}
        simple = 0 < len(props) <= 2 and not (
            flat.get('oneOf') or flat.get('anyOf') or flat.get('additionalProperties')
        )
        if simple:
            # A required body with one field needs that field, whether or not
            # the spec says so.
            only = op['body']['required'] and len(props) == 1
            for f in types.fields(flat, stem, request=True):
                body_args.append(
                    Arg(
                        ident(unique(bare(f.rust), taken)),
                        f.wire,
                        f.ty,
                        f.required or only,
                        In.FORM if form else In.BODY,
                    )
                )
        elif route != Route.SESSION and flat.get('type') == 'string':
            # The spec gives the signed JWT itself; ibkit takes its claims as a
            # JSON object and signs them.
            body_ty = VALUE
        else:
            body_ty = types.ty(schema, stem + 'Request', request=True)
    schemas = op['json_schemas']
    if not schemas:
        result = VALUE
    elif len(schemas) == 1:
        result = types.ty(schemas[0], stem + 'Response')
    else:
        result = types.ty({'anyOf': schemas}, stem + 'Response')
    return Method(
        row,
        op,
        namespace,
        name,
        route,
        rel,
        path_args,
        query_args,
        query_struct,
        body_args,
        body_ty,
        form,
        result,
        op['examples'],
    )


def arg_type(ty: Ty, required: bool) -> str:
    match ty.kind:
        case Kind.STRING:
            t = '&str'
        case Kind.INT | Kind.FLOAT | Kind.BOOL | Kind.ENUM:
            t = ty.rust('models::')
        case Kind.VEC:
            assert ty.inner
            t = (
                '&[&str]'
                if ty.inner.kind == Kind.STRING
                else f'&[{ty.inner.rust("models::")}]'
            )
        case _:
            t = '&' + ty.rust('models::')
    return t if required else f'Option<{t}>'


def text_expr(v: str, ty: Ty) -> str:
    """Rust expression: the query or form text of value `v` (already a reference where it is one)."""
    if ty.kind in SCALARS or ty.kind == Kind.ENUM:
        return f'{v}.to_string()'
    if (
        ty.kind == Kind.VEC
        and ty.inner
        and (ty.inner.kind in SCALARS or ty.inner.kind == Kind.ENUM)
    ):
        return f'{v}.iter().map(ToString::to_string).collect::<Vec<_>>().join(",")'
    return f'wire::json_text({v})?'


def push_lines(target: str, args: list[Arg], json_body: bool) -> list[str]:
    lines: list[str] = []
    for a in args:
        if json_body:
            expr = f'wire::to_json(&{a.rust})?' if a.required else 'wire::to_json(&v)?'
            stmt = f'{target}.insert({rust_str(a.wire)}.into(), {expr});'
        else:
            expr = text_expr(a.rust if a.required else 'v', a.ty)
            stmt = f'{target}.push(({rust_str(a.wire)}.into(), {expr}));'
        lines.append(stmt if a.required else f'if let Some(v) = {a.rust} {{ {stmt} }}')
    return lines


def method_code(m: Method) -> str:
    op = m.op
    lines: list[str] = []
    summary = doc_text(op['summary'], limit=200)
    if summary and not summary.endswith('.'):
        summary += '.'
    lines += doc_lines(summary, '    ')
    desc = doc_text(op['description'])
    if desc and desc != summary.rstrip('.'):
        lines += ['    ///'] + doc_lines(desc, '    ')
    lines += ['    ///', f'    /// `{op["method"]} {op["path"]}`']
    if m.row.get('note'):
        lines += ['    ///'] + doc_lines(doc_text(m.row['note']), '    ')
    if m.row['status'] == Status.DEPRECATED:
        lines.append(f'    #[deprecated(note = {rust_str(m.row.get("note", ""))})]')
    params: list[str] = ['&self']
    if m.route == Route.COMPLIANCE:
        params.append('master_account: &str')
    params += [f'{a.rust}: {arg_type(a.ty, True)}' for a in m.path_args]
    params += [f'{a.rust}: {arg_type(a.ty, a.required)}' for a in m.query_args]
    if m.query_struct:
        params.append(f'query: &models::{m.query_struct.name}')
    params += [f'{a.rust}: {arg_type(a.ty, a.required)}' for a in m.body_args]
    if m.body_ty is not None:
        params.append(f'body: {arg_type(m.body_ty, True)}')
    match op['returns']:
        case Returns.BYTES:
            ret = 'Vec<u8>'
        case Returns.DOCUMENT:
            ret = f'crate::api::Document<{m.result.rust("models::")}>'
        case Returns.JSON:
            ret = m.result.rust('models::')
    lines.append(f'    pub async fn {m.name}({", ".join(params)}) -> Result<{ret}> {{')
    body: list[str] = []
    if m.path_args:
        template = re.sub(r'\{\w+\}', '{}', m.rel_path)
        values = []
        for a in m.path_args:
            if a.ty.kind == Kind.STRING:
                values.append(f'wire::segment({a.rust})')
            elif a.ty.kind == Kind.ENUM:
                values.append(f'wire::segment({a.rust}.as_str())')
            else:
                values.append(a.rust)
        body.append(f'let path = format!({rust_str(template)}, {", ".join(values)});')
        path_expr = '&path'
    else:
        path_expr = rust_str(m.rel_path)
    if m.query_struct:
        body.append('let query = wire::query_pairs(query)?;')
        query_expr = '&query'
    elif m.query_args:
        pushes = push_lines('query', m.query_args, json_body=False)
        mut = 'mut ' if pushes else ''
        body.append(f'let {mut}query: Vec<(String, String)> = Vec::new();')
        body += pushes
        query_expr = '&query'
    else:
        query_expr = '&[]'
    if m.body_args and m.form:
        body.append('let mut form: Vec<(String, String)> = Vec::new();')
        body += push_lines('form', m.body_args, json_body=False)
        body_expr = 'Body::Form(form)'
    elif m.body_args:
        body.append('let mut body = serde_json::Map::new();')
        body += push_lines('body', m.body_args, json_body=True)
        body_expr = 'Body::Json(serde_json::Value::Object(body))'
    elif m.body_ty is not None and m.form:
        body_expr = 'Body::Form(wire::query_pairs(body)?)'
    elif m.body_ty is not None:
        body_expr = 'Body::Json(wire::to_json(body)?)'
    else:
        body_expr = 'Body::Empty'
    route = (
        'Route::Compliance { master_account }'
        if m.route == Route.COMPLIANCE
        else f'Route::{m.route}'
    )
    call = f'self.client.web.exchange({route}, Method::{op["method"]}, {path_expr}, {query_expr}, {body_expr}).await?'
    match op['returns']:
        case Returns.BYTES:
            body.append(f'Ok({call}.body)')
        case Returns.DOCUMENT:
            body.append(f'wire::document({call})')
        case Returns.JSON:
            body.append(f'wire::decode({call})')
    lines += ['        ' + b for b in body]
    lines.append('    }')
    return '\n'.join(lines)


# ---- models ---------------------------------------------------------------------


def model_code(model: Model) -> str:
    if isinstance(model, EnumDef):
        lines = [
            'string_enum! {',
            *doc_lines(model.doc, '    '),
            f'    {model.name} {{',
        ]
        lines += [f'        {v} = {rust_str(w)},' for v, w in model.values]
        lines += ['    }', '}']
        return '\n'.join(lines)
    lines = doc_lines(model.doc)
    if isinstance(model, UnionDef):
        lines += [
            '#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]',
            '#[serde(untagged)]',
            f'pub enum {model.name} {{',
        ]
        lines += [f'    {v}({t.rust()}),' for v, t in model.variants]
        first = model.variants[0][0]
        lines += [
            '}',
            '',
            f'impl Default for {model.name} {{',
            f'    fn default() -> Self {{ Self::{first}(Default::default()) }}',
            '}',
        ]
        return '\n'.join(lines)
    lines += [
        '#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]',
        f'pub struct {model.name} {{',
    ]
    for f in model.fields:
        attrs: list[str] = []
        if bare(f.rust) != f.wire:
            attrs.append(f'rename = {rust_str(f.wire)}')
        rust_ty = f.ty.rust()
        if f.ty.kind == Kind.STRUCT and f.ty.name == model.name:
            rust_ty = f'Box<{rust_ty}>'
        if not f.required:
            rust_ty = f'Option<{rust_ty}>'
            attrs += ['default', 'skip_serializing_if = "Option::is_none"']
        if f.ty.lenient() and not model.query:
            attrs.append('deserialize_with = "crate::api::wire::lenient"')
        elif f.ty.kind == Kind.VEC and not model.query:
            attrs.append('deserialize_with = "crate::api::wire::many"')
        lines += doc_lines(f.doc, '    ')
        if attrs:
            lines.append(f'    #[serde({", ".join(attrs)})]')
        lines.append(f'    pub {f.rust}: {rust_ty},')
    lines += [
        '    /// Fields that the spec does not list.',
        '    #[serde(flatten)]',
        '    pub extra: serde_json::Map<String, serde_json::Value>,',
        '}',
    ]
    return '\n'.join(lines)


# ---- tests -----------------------------------------------------------------------


@dataclass
class Sample:
    expr: str  # Rust argument expression
    text: str  # Rust expression of the expected query or form text (String)
    json: str  # Rust expression of the expected JSON (serde_json::Value)
    plain: str = ''  # the text on the wire, for scalars and enums


def sample(ty: Ty, n: int, types: Types, owned: bool = False) -> Sample:
    """An argument value and what IBKR must receive for it."""
    lit = lambda s: f'{rust_str(s)}.to_string()'
    match ty.kind:
        case Kind.STRING:
            v = f's{n}'
            return Sample(
                f'{rust_str(v)}.to_string()' if owned else rust_str(v),
                lit(v),
                f'serde_json::json!({rust_str(v)})',
                v,
            )
        case Kind.INT:
            return Sample(str(n), lit(str(n)), f'serde_json::json!({n})', str(n))
        case Kind.FLOAT:
            return Sample(
                f'{n}.5', lit(f'{n}.5'), f'serde_json::json!({n}.5)', f'{n}.5'
            )
        case Kind.BOOL:
            return Sample('true', lit('true'), 'serde_json::json!(true)', 'true')
        case Kind.ENUM:
            model = types.models[ty.name]
            assert isinstance(model, EnumDef)
            variant, wire = model.values[0]
            return Sample(
                f'models::{ty.name}::{variant}',
                lit(wire),
                f'serde_json::json!({rust_str(wire)})',
                wire,
            )
        case Kind.VEC:
            assert ty.inner
            inner = ty.inner
            if inner.kind in SCALARS or inner.kind == Kind.ENUM:
                a, b = (
                    sample(inner, n, types, owned),
                    sample(inner, n + 1, types, owned),
                )
                expr = (
                    f'vec![{a.expr}, {b.expr}]' if owned else f'&[{a.expr}, {b.expr}]'
                )
                return Sample(
                    expr,
                    f'[{a.text}, {b.text}].join(",")',
                    f'serde_json::json!([{a.json}, {b.json}])',
                )
            return Sample(
                'Vec::new()' if owned else '&[]', lit('[]'), 'serde_json::json!([])'
            )
        case Kind.VALUE:
            v = f'serde_json::json!({{"k{n}": {n}}})'
            return Sample(v if owned else f'&{v}', f'{v}.to_string()', v)
        case _:
            t = ty.rust('models::')
            d = f'<{t}>::default()'
            return Sample(
                d if owned else f'&{d}',
                f'serde_json::to_string(&{d}).unwrap()',
                f'serde_json::to_value({d}).unwrap()',
            )


def table_test(m: Method, types: Types) -> str:
    n = 1
    args: list[str] = []
    expected_path = '/' + m.op['path'].lstrip('/')
    path_values: list[str] = []
    if m.route == Route.COMPLIANCE:
        args.append('"F100"')
    for a in m.path_args:
        s = sample(a.ty, n, types)
        n += 1
        args.append(s.expr)
        path_values.append(s.plain)
    query: list[str] = []
    if m.query_struct:
        inits: list[str] = []
        for f in m.query_struct.fields:
            s = sample(f.ty, n, types, owned=True)
            n += 1
            inits.append(f'{f.rust}: {s.expr if f.required else f"Some({s.expr})"}')
            query.append(f'({rust_str(f.wire)}, {s.text})')
        args.append(
            f'&models::{m.query_struct.name} {{ {", ".join(inits)}, ..Default::default() }}'
        )
    for a in m.query_args:
        s = sample(a.ty, n, types)
        n += 1
        args.append(s.expr if a.required else f'Some({s.expr})')
        query.append(f'({rust_str(a.wire)}, {s.text})')
    entries: list[str] = []
    for a in m.body_args:
        s = sample(a.ty, n, types)
        n += 1
        args.append(s.expr if a.required else f'Some({s.expr})')
        entries.append(f'({rust_str(a.wire)}, {s.text if m.form else s.json})')
    if m.body_ty is not None:
        s = sample(m.body_ty, n, types)
        args.append(s.expr)
        if m.form:
            body = f'support::form_of(&{s.json})'
        else:
            body = s.json
    elif m.form:
        body = f'support::strings(vec![{", ".join(entries)}])'
    elif m.body_args:
        body = f'support::object(vec![{", ".join(entries)}])'
    else:
        body = 'serde_json::Value::Null'
    values = iter(path_values)
    path = (
        rust_str(re.sub(r'\{\w+\}', lambda _: next(values), expected_path))
        + '.to_string()'
    )
    client = 'session' if m.route == Route.SESSION else 'oauth2'
    ns = snake(m.namespace)
    return '\n'.join(
        [
            '#[tokio::test]',
            f'async fn {ns}_{m.name}() {{',
            f'    let (client, mut seen) = support::{client}().await;',
            f'    let _ = client.{ns}().{m.name}({", ".join(args)}).await;',
            f'    support::expect(&mut seen, {rust_str(m.op["method"])}, {path}, vec![{", ".join(query)}], {body}).await;',
            '}',
        ]
    )


def examples_test(m: Method) -> str | None:
    if m.op['returns'] == Returns.BYTES or m.result == VALUE or not m.examples:
        return None
    lines = ['#[test]', f'fn {snake(m.namespace)}_{m.name}() {{']
    for ex in m.examples:
        reason = EXAMPLE_SKIPS.get((m.row['operation'], ex['name']))
        if reason:
            lines.append(f'    // Not decoded: {ex["status"]} {ex["name"]}. {reason}')
            continue
        text = json.dumps(ex['value'], ensure_ascii=False)
        hashes = '#' * (
            max((len(h) for h in re.findall(r'"(#+)', text)), default=0) + 1
        )
        label = f'{ex["status"]} {ex["name"]}'
        lines.append(
            f'    decode::<{m.result.rust("models::")}>({rust_str(label)}, r{hashes}"{text}"{hashes});'
        )
    lines.append('}')
    return '\n'.join(lines)


# ---- main ------------------------------------------------------------------------


def header(gw: dict[str, Any], cp: dict[str, Any], comment: str) -> str:
    return '\n'.join(
        [
            f'{comment} @generated by scripts/gen_web_api.py. Do not edit.',
            f'{comment} From "{gw["info"]["title"]}" {gw["info"]["version"]} ({GW_URL}),',
            f'{comment} "{cp["info"]["title"]}" {cp["info"]["version"]} ({CP_URL})',
            f'{comment} and api-map/web.toml. Regenerate: uv run scripts/gen_web_api.py',
        ]
    )


def rustfmt(paths: list[Path]) -> None:
    exe = shutil.which('rustfmt')
    if exe is None:
        sys.exit(
            'rustfmt is not on PATH. Install it with `rustup component add rustfmt`, then run this script again.'
        )
    subprocess.run([exe, '--edition', '2024', *map(str, paths)], check=True)


def main() -> int:
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    parser.add_argument(
        '--gw',
        default=GW_URL,
        help='path or URL of the 2.41.0 spec (default: download)',
    )
    parser.add_argument(
        '--cp',
        default=CP_URL,
        help='path or URL of the Client Portal spec (default: download)',
    )
    args = parser.parse_args()

    gw, cp = load(args.gw), load(args.cp)
    specs = Specs(gw, cp)
    rows: list[MapRow] = tomllib.loads((ROOT / 'api-map/web.toml').read_text())['web']
    types = Types(specs)
    for op in specs.ops.values():
        holder = {i: schema for i, schema in enumerate(op['json_schemas'])}
        for ex in op['examples']:
            types.reconcile(holder, ex['schema'], ex['value'])
        op['json_schemas'] = [holder[i] for i in range(len(op['json_schemas']))]
    methods: list[Method] = []
    namespaces: dict[str, list[Method]] = {}
    problems: list[str] = []
    for row in rows:
        target = row.get('target', '')
        if '::' in target:
            namespaces.setdefault(target.split('::')[0], [])
        op = specs.ops.get(row['operation'])
        if row['status'] not in (Status.API, Status.DEPRECATED):
            continue
        if op is None:
            if not row.get('handwritten'):
                problems.append(
                    f'{row["operation"]}: in neither spec; give it `handwritten = true` and write the method in crates/ibkit-web/src/api/'
                )
            continue
        method = build_method(types, row, op)
        if not row.get('handwritten'):
            methods.append(method)
            namespaces[method.namespace].append(method)
    if problems:
        sys.exit('\n'.join(problems))

    OUT.mkdir(parents=True, exist_ok=True)
    for old in OUT.glob('*.rs'):
        old.unlink()
    written: list[Path] = []
    head = header(gw, cp, '//')

    models = [
        head,
        '',
        '//! Request and response types of the Web API.',
        '',
        'use crate::api::wire::string_enum;',
        'use serde::{Deserialize, Serialize};',
        '',
    ]
    models += [model_code(m) + '\n' for _, m in sorted(types.models.items())]
    (OUT / 'models.rs').write_text('\n'.join(models))
    written.append(OUT / 'models.rs')

    mod = [head, '', '//! Namespaces of [`Client`], one per group of endpoints.', '']
    mod += [
        '#![allow(clippy::large_enum_variant, clippy::enum_variant_names, clippy::upper_case_acronyms)]',
        '',
    ]
    mod += ['pub mod models;']
    mod += [f'mod {snake(ns)};' for ns in sorted(namespaces) if namespaces[ns]]
    mod += ['', 'use super::Client;', '']
    for ns in sorted(namespaces):
        mod += doc_lines(NAMESPACE_DOCS.get(ns, ''))
        mod += [
            '#[derive(Clone, Copy)]',
            f"pub struct {ns}<'a> {{",
            "    pub(crate) client: &'a Client,",
            '}',
            '',
        ]
    mod.append('impl Client {')
    for ns in sorted(namespaces):
        mod += doc_lines(NAMESPACE_DOCS.get(ns, ''), '    ')
        mod += [
            f"    pub fn {snake(ns)}(&self) -> {ns}<'_> {{",
            f'        {ns} {{ client: self }}',
            '    }',
        ]
    mod.append('}')
    (OUT / 'mod.rs').write_text('\n'.join(mod) + '\n')
    written.append(OUT / 'mod.rs')

    for ns, ms in sorted(namespaces.items()):
        if not ms:
            continue
        code = '\n\n'.join(method_code(m) for m in ms)
        uses = ['use crate::client::{Body, Result, Route};', 'use reqwest::Method;']
        if 'wire::' in code:
            uses.insert(0, 'use crate::api::wire;')
        if 'models::' in code:
            uses.insert(0, 'use super::models;')
        text = [head, '', *uses, '', f"impl super::{ns}<'_> {{", code, '}', '']
        path = OUT / f'{snake(ns)}.rs'
        path.write_text('\n'.join(text))
        written.append(path)

    table = [
        head,
        '',
        '//! Every generated method sends the HTTP method, path, query and body of its operation.',
        '',
    ]
    table += [
        '#![allow(deprecated)]',
        '',
        'mod support;',
        '',
        'use ibkit_web::api::models;',
        '',
    ]
    table += [table_test(m, types) + '\n' for m in methods]
    (TESTS / 'api_table.rs').write_text('\n'.join(table))
    written.append(TESTS / 'api_table.rs')

    examples = [
        head,
        '',
        '//! The response examples of the spec decode into the generated types.',
        '',
    ]
    examples += [
        'use ibkit_web::api::models;',
        '',
        'fn decode<T: serde::de::DeserializeOwned>(name: &str, text: &str) {',
    ]
    examples += [
        '    if let Err(e) = serde_json::from_str::<T>(text) {',
        '        panic!("example {name} does not decode as {}: {e}", std::any::type_name::<T>());',
        '    }',
        '}',
        '',
    ]
    examples += [t + '\n' for m in methods if (t := examples_test(m))]
    (TESTS / 'api_examples.rs').write_text('\n'.join(examples))
    written.append(TESTS / 'api_examples.rs')

    rustfmt(written)
    print(
        f'{len(methods)} methods in {sum(1 for v in namespaces.values() if v)} namespaces, {len(types.models)} types',
        file=sys.stderr,
    )
    return 0


if __name__ == '__main__':
    sys.exit(main())
