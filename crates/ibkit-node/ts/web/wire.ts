// The one place where Web API values cross to and from the native addon. The
// addon speaks the serde form of ibkit_web's models: IBKR's wire names, and
// the values that ibkit_web already decoded leniently (a number that IBKR
// sent as a string is a number). Here a model's fields get their camelCase
// names, a field that IBKR did not send is `null`, and fields that the spec
// does not list go to `extra`.
import { guarded, InvalidArgumentError } from "../errors.js"
import type { Json, KeepAliveCore, WebClientCore } from "../native.js"
import { STRUCTS, UNIONS } from "./schema.js"

/** How a value converts: 0 as it is; a model name; `['l', t]` a list of
 * `t`; `['m', t]` a map of `t`; `['d', t]` a `Document` of `t`; `'b'` bytes. */
export type Schema = 0 | string | ["l" | "m" | "d", Schema]

/** A request value of model `T`: a field that may be `null` may be left out. */
export type Input<T> = T extends readonly (infer U)[]
  ? Input<U>[]
  : T extends object
    ? {
        [K in keyof T as K extends "extra" ? never : null extends T[K] ? K : never]?: Input<T[K]>
      } & {
        [K in keyof T as K extends "extra" ? never : null extends T[K] ? never : K]: Input<T[K]>
      } & { extra?: Record<string, unknown> }
    : T

/** An answer that is JSON or a file, depending on the format the request
 * asked for (statements, tax documents and trade confirmations). */
export type Document<T> =
  | { type: "json"; value: T }
  | { type: "file"; contentType: string; bytes: Uint8Array }

type Fields = { byWire: Map<string, [string, Schema]>; byName: Map<string, [string, Schema]> }
const fields = new Map<string, Fields>()

/** The fields of model `name`: of a struct, or of every struct variant of a union. */
function fieldsOf(name: string): Fields {
  let found = fields.get(name)
  if (found === undefined) {
    found = { byWire: new Map(), byName: new Map() }
    const add = (model: Schema) => {
      if (typeof model !== "string") return
      for (const [wire, ts, type] of STRUCTS[model] ?? []) {
        found!.byWire.set(wire, [ts, type])
        found!.byName.set(ts, [wire, type])
      }
      for (const variant of UNIONS[model] ?? []) add(variant)
    }
    add(name)
    fields.set(name, found)
  }
  return found
}

const isObject = (v: unknown): v is Record<string, unknown> =>
  v !== null && typeof v === "object" && !Array.isArray(v)

/** A native answer as the TypeScript type of `schema`. */
export function fromWire(value: Json, schema: Schema): Json {
  if (schema === 0 || value === null || value === undefined) return value ?? null
  if (schema === "b") return Buffer.from(value, "base64")
  if (Array.isArray(schema)) {
    const [kind, inner] = schema
    if (kind === "d") {
      return value.type === "json"
        ? { type: "json", value: fromWire(value.value, inner) }
        : {
            type: "file",
            contentType: value.contentType,
            bytes: Buffer.from(value.bytes, "base64"),
          }
    }
    if (kind === "l") return Array.isArray(value) ? value.map((v) => fromWire(v, inner)) : value
    return isObject(value)
      ? Object.fromEntries(Object.entries(value).map(([k, v]) => [k, fromWire(v, inner)]))
      : value
  }
  if (Array.isArray(value)) {
    const list = (UNIONS[schema] ?? []).find((v) => Array.isArray(v))
    return list === undefined ? value : fromWire(value, list)
  }
  if (!isObject(value)) return value
  const { byWire, byName } = fieldsOf(schema)
  const out: Record<string, unknown> = {}
  // Every field of a struct, `null` when IBKR did not send it.
  if (STRUCTS[schema] !== undefined) for (const ts of byName.keys()) out[ts] = null
  const extra: Record<string, unknown> = {}
  for (const [wire, v] of Object.entries(value)) {
    const field = byWire.get(wire)
    if (field === undefined) extra[wire] = v
    else out[field[0]] = fromWire(v, field[1])
  }
  out.extra = extra
  return out
}

/** A request value of the TypeScript type of `schema` in its serde form. */
export function toWire(value: unknown, schema: Schema): Json {
  if (schema === 0 || value === null || value === undefined) return value ?? null
  if (Array.isArray(schema)) {
    const [, inner] = schema
    if (Array.isArray(value)) return value.map((v) => toWire(v, inner))
    return isObject(value)
      ? Object.fromEntries(Object.entries(value).map(([k, v]) => [k, toWire(v, inner)]))
      : value
  }
  if (Array.isArray(value)) {
    const list = (UNIONS[schema] ?? []).find((v) => Array.isArray(v))
    return list === undefined ? value : toWire(value, list)
  }
  if (!isObject(value)) return value
  const { byName } = fieldsOf(schema)
  const out: Record<string, unknown> = {}
  for (const [ts, v] of Object.entries(value)) {
    if (ts === "extra" || v === null || v === undefined) continue
    const field = byName.get(ts)
    if (field === undefined) {
      throw new InvalidArgumentError(
        `${schema} has no field ${JSON.stringify(ts)}; use the camelCase fields of the ${schema} interface, or put the fields that it does not list in \`extra\``,
      )
    }
    out[field[0]] = toWire(v, field[1])
  }
  return { ...out, ...(isObject(value.extra) ? value.extra : {}) }
}

/** A namespace of the Web API client. */
export class Namespace {
  constructor(protected readonly core: WebClientCore) {}

  /** Call the native method `op` with `args`, converted by `types`, and read
   * its answer as `ret`. */
  protected async call<T>(op: string, args: unknown[], types: Schema[], ret: Schema): Promise<T> {
    const wire = args.map((a, i) => toWire(a, types[i] ?? 0))
    return fromWire(await guarded(this.core.call(op, wire)), ret)
  }
}

/** Sends `POST /tickle` on its interval until it is closed. */
export class KeepAlive implements Disposable {
  constructor(private readonly core: KeepAliveCore) {}

  /** Stop sending. */
  close(): void {
    this.core.close()
  }

  [Symbol.dispose](): void {
    this.close()
  }
}
