// The one converter between the TWS wire types (the serde form of
// ibkit_tws::types) and their models in tws_models.ts: the friendly names
// (`side`, `quantity`, `limitPrice`, `stopPrice`, the execution's
// `account`), the sides as `'buy'` and `'sell'`, and `null` for IB's
// placeholders (UNSET_DOUBLE, UNSET_INTEGER, an empty text). `fromWire`
// finds the wire types in any answer by their fields, so every answer of
// the client gets these models.
import { InvalidArgumentError } from "./errors.js"
import type { Json } from "./native.js"
import { CONDITION_TYPES, TWS_SCHEMA, TWS_WIRE_DEFAULTS } from "./tws_models.js"
import { toWire } from "./wire.js"

const UNSET_DOUBLE = 1.7976931348623157e308
const UNSET_INTEGER = 2147483647
const invert = (map: Record<string, string>) =>
  Object.fromEntries(Object.entries(map).map(([k, v]) => [v, k]))
const ACTION: Record<string, string> = { BUY: "buy", SELL: "sell", SSHORT: "sellShort" }
const EXEC_SIDE: Record<string, string> = { BOT: "buy", SLD: "sell", SSHORT: "sellShort" }
const CONDITION_TAGS: Record<string, string> = invert(CONDITION_TYPES)
const TO_ACTION = invert(ACTION)
const TO_EXEC_SIDE = invert(EXEC_SIDE)

/** The model field names of the wire type `type`. */
export const fieldsOf = (type: string): string[] => (TWS_SCHEMA[type] ?? []).map(([key]) => key)

/** The model of the wire value `value` of type `type`. */
export function fromTws<T>(type: string, value: Json): T {
  if (value === null || value === undefined) return value as T
  if (type === "OrderCondition") {
    const { condType, ...fields } = value as Record<string, unknown>
    return { type: CONDITION_TAGS[condType as string] ?? condType, ...fields } as T
  }
  const wire = value as Record<string, unknown>
  const out: Record<string, unknown> = {}
  for (const [key, name, kind] of TWS_SCHEMA[type] ?? []) {
    const v = wire[name]
    if (kind === "U") out[key] = v === UNSET_DOUBLE ? null : v
    else if (kind === "I") out[key] = v === UNSET_INTEGER ? null : v
    else if (kind === "S") out[key] = v === "" ? null : v
    else if (kind === "action") out[key] = ACTION[v as string] ?? v
    else if (kind === "execSide") out[key] = v === "" ? null : (EXEC_SIDE[v as string] ?? v)
    else if (typeof kind === "string") out[key] = fromTws(kind, v as Json)
    else if (Array.isArray(kind))
      out[key] = ((v as Json[] | undefined) ?? []).map((item) => fromTws(kind[0] as string, item))
    else out[key] = v
  }
  return out as T
}

/** The wire value of the model `value` (any subset of its fields) of type
 * `type`; `what` names the value in errors. */
export function toTws(type: string, value: unknown, what: string = type): Json {
  if (value === null || value === undefined) return null
  if (type === "OrderCondition") {
    const { type: tag, ...fields } = value as Record<string, unknown>
    const condType = (CONDITION_TYPES as Record<string, string>)[tag as string]
    if (condType === undefined) {
      throw new InvalidArgumentError(
        `${what} has the type ${JSON.stringify(tag)}; use ${Object.keys(CONDITION_TYPES)
          .map((t) => `'${t}'`)
          .join(", ")}.`,
      )
    }
    return toWire({ condType, ...fields })
  }
  const rows = TWS_SCHEMA[type] ?? []
  const out: Record<string, Json> = {}
  for (const [key, v] of Object.entries(value as Record<string, unknown>)) {
    if (v === undefined) continue
    const row = rows.find(([k]) => k === key)
    if (row === undefined) {
      throw new InvalidArgumentError(
        `${what} has no field ${JSON.stringify(key)}. Use the fields of ${type}: ${fieldsOf(type).join(", ")}.`,
      )
    }
    const [, name, kind] = row
    if (kind === "U") out[name] = v === null ? UNSET_DOUBLE : (v as number)
    else if (kind === "I") out[name] = v === null ? UNSET_INTEGER : (v as number)
    else if (kind === "S") out[name] = v === null ? "" : (v as string)
    else if (kind === "action" || kind === "execSide") {
      const map = kind === "action" ? TO_ACTION : TO_EXEC_SIDE
      // '' is an order without a side yet, as TWS's default.
      const side = v === "" || v === null ? "" : map[v as string]
      if (side === undefined) {
        throw new InvalidArgumentError(
          `${what}.${key} is ${JSON.stringify(v)}; use ${Object.keys(map)
            .map((s) => `'${s}'`)
            .join(", ")}.`,
        )
      }
      out[name] = side
    } else if (typeof kind === "string") out[name] = toTws(kind, v, `${what}.${key}`)
    else if (Array.isArray(kind))
      out[name] = (v as unknown[]).map((item, i) =>
        toTws(kind[0] as string, item, `${what}.${key}[${i}]`),
      )
    else out[name] = toWire(v)
  }
  return out
}

/** The Rust default of the wire type `type`, as its model. */
export const defaultOf = <T>(type: string): T =>
  fromTws<T>(type, structuredClone(TWS_WIRE_DEFAULTS[type]) as Json)

/** The wire type of each set of wire field names. */
const SIGNATURES = new Map(
  Object.entries(TWS_SCHEMA).map(([type, rows]) => [signature(rows.map(([, name]) => name)), type]),
)

function signature(names: string[]): string {
  return [...names].sort().join(",")
}

/** The wire type that the object `value` is (serde writes every field of a
 * wire type, and no two have the same fields), or undefined. */
export const wireTypeOf = (value: object): string | undefined =>
  SIGNATURES.get(signature(Object.keys(value)))
