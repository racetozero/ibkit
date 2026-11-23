//! Wire support for the generated API: tolerant decoding of IBKR's JSON,
//! string enums that keep unknown values, and query and path encoding.

use crate::client::{Answer, Result, WebError};
use serde::de::{DeserializeOwned, Error as _};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

/// A scalar that IBKR sends in more than one JSON form: numbers as strings
/// (`"265598"`), strings as numbers, booleans as `"true"` or `1`. The spec
/// gives one type; the server does not always follow it.
pub(crate) trait Lenient: Sized {
    fn from_json(v: Value) -> std::result::Result<Self, String>;
}

impl Lenient for String {
    fn from_json(v: Value) -> std::result::Result<Self, String> {
        match v {
            Value::String(s) => Ok(s),
            Value::Number(n) => Ok(n.to_string()),
            Value::Bool(b) => Ok(b.to_string()),
            other => Err(format!("expected a string, got {other}")),
        }
    }
}

impl Lenient for i64 {
    fn from_json(v: Value) -> std::result::Result<Self, String> {
        match &v {
            Value::Number(n) => n
                .as_i64()
                .or_else(|| n.as_f64().filter(|f| f.fract() == 0.0).map(|f| f as i64))
                .ok_or_else(|| format!("expected an integer, got {n}")),
            Value::String(s) => s
                .trim()
                .parse()
                .map_err(|_| format!("expected an integer, got {s:?}")),
            Value::Bool(b) => Ok(i64::from(*b)),
            other => Err(format!("expected an integer, got {other}")),
        }
    }
}

impl Lenient for f64 {
    fn from_json(v: Value) -> std::result::Result<Self, String> {
        match &v {
            Value::Number(n) => n
                .as_f64()
                .ok_or_else(|| format!("expected a number, got {n}")),
            Value::String(s) => s
                .trim()
                .parse()
                .map_err(|_| format!("expected a number, got {s:?}")),
            other => Err(format!("expected a number, got {other}")),
        }
    }
}

impl Lenient for bool {
    fn from_json(v: Value) -> std::result::Result<Self, String> {
        match &v {
            Value::Bool(b) => Ok(*b),
            Value::Number(n) => Ok(n.as_f64() != Some(0.0)),
            Value::String(s) => match s.trim().to_ascii_lowercase().as_str() {
                "true" | "1" | "t" | "y" | "yes" => Ok(true),
                "false" | "0" | "f" | "n" | "no" | "" => Ok(false),
                _ => Err(format!("expected a boolean, got {s:?}")),
            },
            other => Err(format!("expected a boolean, got {other}")),
        }
    }
}

impl<T: Lenient> Lenient for Option<T> {
    fn from_json(v: Value) -> std::result::Result<Self, String> {
        match v {
            Value::Null => Ok(None),
            Value::String(s) if s.is_empty() => Ok(T::from_json(Value::String(s)).ok()),
            other => T::from_json(other).map(Some),
        }
    }
}

impl<T: Lenient> Lenient for Vec<T> {
    fn from_json(v: Value) -> std::result::Result<Self, String> {
        match v {
            Value::Array(items) => items.into_iter().map(T::from_json).collect(),
            Value::Null => Ok(Vec::new()),
            // A single value where the spec has a list.
            other => T::from_json(other).map(|one| vec![one]),
        }
    }
}

/// `deserialize_with` for every scalar field of the generated models.
pub(crate) fn lenient<'de, D: Deserializer<'de>, T: Lenient>(
    d: D,
) -> std::result::Result<T, D::Error> {
    T::from_json(Value::deserialize(d)?).map_err(D::Error::custom)
}

/// A list that IBKR sometimes sends as one object where the spec has a
/// list (`displayRule`, for example).
pub(crate) trait Many: Sized {
    fn from_json(v: Value) -> std::result::Result<Self, String>;
}

impl<T: DeserializeOwned> Many for Vec<T> {
    fn from_json(v: Value) -> std::result::Result<Self, String> {
        let items = match v {
            Value::Array(items) => items,
            Value::Null => Vec::new(),
            one => vec![one],
        };
        items
            .into_iter()
            .map(|item| serde_json::from_value(item).map_err(|e| e.to_string()))
            .collect()
    }
}

impl<T: DeserializeOwned> Many for Option<Vec<T>> {
    fn from_json(v: Value) -> std::result::Result<Self, String> {
        match v {
            Value::Null => Ok(None),
            other => <Vec<T> as Many>::from_json(other).map(Some),
        }
    }
}

/// `deserialize_with` for list fields of objects in the generated models.
pub(crate) fn many<'de, D: Deserializer<'de>, T: Many>(d: D) -> std::result::Result<T, D::Error> {
    T::from_json(Value::deserialize(d)?).map_err(D::Error::custom)
}

/// A closed set of strings from the spec, plus `Other` for a value that the
/// spec does not list, so that a new value from IBKR does not fail a whole
/// answer.
macro_rules! string_enum {
    ($(#[$meta:meta])* $name:ident { $first:ident = $first_wire:literal $(, $variant:ident = $wire:literal)* $(,)? }) => {
        $(#[$meta])*
        #[derive(Clone, Debug, PartialEq, Eq, Hash)]
        pub enum $name {
            $first,
            $($variant,)*
            /// A value that the spec does not list.
            Other(String),
        }

        impl $name {
            /// The value on the wire.
            pub fn as_str(&self) -> &str {
                match self {
                    Self::$first => $first_wire,
                    $(Self::$variant => $wire,)*
                    Self::Other(s) => s,
                }
            }
        }

        // Empty, not the first value: a required field that the caller
        // leaves unset must not be sent as a real choice such as BUY.
        impl Default for $name {
            fn default() -> Self {
                Self::Other(String::new())
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(self.as_str())
            }
        }

        impl From<&str> for $name {
            fn from(s: &str) -> Self {
                match s {
                    $first_wire => Self::$first,
                    $($wire => Self::$variant,)*
                    other => Self::Other(other.to_string()),
                }
            }
        }

        impl serde::Serialize for $name {
            fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
                s.serialize_str(self.as_str())
            }
        }

        impl<'de> serde::Deserialize<'de> for $name {
            fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
                match serde_json::Value::deserialize(d)? {
                    serde_json::Value::String(s) => Ok(Self::from(s.as_str())),
                    serde_json::Value::Number(n) => Ok(Self::from(n.to_string().as_str())),
                    serde_json::Value::Bool(b) => Ok(Self::from(b.to_string().as_str())),
                    other => Err(<D::Error as serde::de::Error>::custom(format!(
                        "expected a string for {}, got {other}",
                        stringify!($name)
                    ))),
                }
            }
        }
    };
}
pub(crate) use string_enum;

/// `v` as JSON.
pub(crate) fn to_json<T: Serialize + ?Sized>(v: &T) -> Result<Value> {
    serde_json::to_value(v).map_err(|e| {
        WebError::Invalid(format!(
            "a request value cannot be written as JSON: {e}; use string map keys and finite numbers"
        ))
    })
}

/// `v` as JSON text, for query parameters that carry a JSON object.
pub(crate) fn json_text<T: Serialize + ?Sized>(v: &T) -> Result<String> {
    Ok(to_json(v)?.to_string())
}

/// The fields of a query struct as query pairs: absent fields are left
/// out, lists are comma-separated, objects are JSON text.
pub(crate) fn query_pairs<T: Serialize>(query: &T) -> Result<Vec<(String, String)>> {
    let text = |v: Value| match v {
        Value::String(s) => s,
        other => other.to_string(),
    };
    let Value::Object(fields) = to_json(query)? else {
        return Ok(Vec::new());
    };
    Ok(fields
        .into_iter()
        .filter(|(_, v)| !v.is_null())
        .map(|(k, v)| match v {
            Value::Array(items) => {
                let items: Vec<String> = items.into_iter().map(text).collect();
                (k, items.join(","))
            }
            other => (k, text(other)),
        })
        .collect())
}

/// `s` percent-encoded for one path segment.
pub(crate) fn segment(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// The answer as `T`. An empty body decodes as JSON `null`; a body that is
/// not JSON decodes as a JSON string.
pub(crate) fn decode<T: DeserializeOwned>(answer: Answer) -> Result<T> {
    let text = String::from_utf8_lossy(&answer.body);
    let parsed = if text.trim().is_empty() {
        T::deserialize(Value::Null)
    } else {
        serde_json::from_str(&text).or_else(|e| {
            if serde_json::from_str::<Value>(&text).is_ok() {
                Err(e)
            } else {
                T::deserialize(Value::String(text.to_string())).map_err(|_| e)
            }
        })
    };
    parsed.map_err(|source| WebError::Decode {
        method: answer.method,
        url: answer.url,
        type_name: std::any::type_name::<T>(),
        source,
        body: text.chars().take(500).collect(),
    })
}

/// The answer as JSON `T`, or as a file when IBKR sends another content
/// type (a PDF statement, for example).
pub(crate) fn document<T: DeserializeOwned>(answer: Answer) -> Result<super::Document<T>> {
    if answer.content_type.contains("json") {
        return decode(answer).map(super::Document::Json);
    }
    Ok(super::Document::File {
        content_type: answer.content_type,
        bytes: answer.body,
    })
}
