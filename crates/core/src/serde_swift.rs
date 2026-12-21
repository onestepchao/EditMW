//! Helpers matching macOS Swift `JSONEncoder` / `JSONDecoder` wire formats so `.room` files
//! open losslessly on both macOS Editroom and Windows Editroom.

use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use serde::de::{self, MapAccess, SeqAccess, Visitor};
use serde::ser::SerializeSeq;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use uuid::Uuid;

/// Seconds between Unix epoch (1970-01-01) and Apple's `Date` reference epoch (2001-01-01).
pub const APPLE_REFERENCE_EPOCH: f64 = 978_307_200.0;

/// Current time as Apple's `Date.timeIntervalSinceReferenceDate`, matching Swift `JSONEncoder`'s
/// default `.deferredToDate` encoding.
pub fn now_swift_date() -> f64 {
    let unix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0);
    unix - APPLE_REFERENCE_EPOCH
}

/// Serializes `Uuid` in UPPERCASE hyphenated form (matching `UUID.uuidString` in Swift).
pub mod upper_uuid {
    use super::*;

    pub fn serialize<S: Serializer>(id: &Uuid, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&id.hyphenated().encode_upper(&mut Uuid::encode_buffer()))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Uuid, D::Error> {
        let text = String::deserialize(d)?;
        Uuid::parse_str(&text).map_err(de::Error::custom)
    }
}

/// Serializes `Option<Uuid>` in UPPERCASE hyphenated form.
pub mod opt_upper_uuid {
    use super::*;

    pub fn serialize<S: Serializer>(id: &Option<Uuid>, s: S) -> Result<S::Ok, S::Error> {
        match id {
            Some(u) => s.serialize_str(&u.hyphenated().encode_upper(&mut Uuid::encode_buffer())),
            None => s.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Uuid>, D::Error> {
        let opt = Option::<String>::deserialize(d)?;
        match opt {
            Some(text) => Uuid::parse_str(&text).map(Some).map_err(de::Error::custom),
            None => Ok(None),
        }
    }
}

/// Serializes `Option<Vec<u8>>` as Base64 string, matching Swift `JSONEncoder` default for `Data`.
pub mod opt_base64 {
    use super::*;

    pub fn serialize<S: Serializer>(bytes: &Option<Vec<u8>>, s: S) -> Result<S::Ok, S::Error> {
        match bytes {
            Some(b) => s.serialize_str(&B64.encode(b)),
            None => s.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Vec<u8>>, D::Error> {
        let opt = Option::<String>::deserialize(d)?;
        match opt {
            Some(text) => B64.decode(text.trim()).map(Some).map_err(de::Error::custom),
            None => Ok(None),
        }
    }
}

/// Swift Foundation's `UUID` does not conform to `CodingKeyRepresentable`, so Swift `JSONEncoder`
/// encodes `[UUID: [V]]` as a flat alternating JSON array `[uuid1, val1, uuid2, val2, ...]`.
///
/// We serialize as that exact flat alternating array (so Mac Editroom can read Windows saves),
/// and accept BOTH flat alternating arrays and JSON object maps `{ "uuid": [...] }` on load.
pub mod swift_uuid_map {
    use super::*;

    pub fn serialize<V, S>(map: &Option<BTreeMap<Uuid, V>>, s: S) -> Result<S::Ok, S::Error>
    where
        V: Serialize,
        S: Serializer,
    {
        match map {
            None => s.serialize_none(),
            Some(m) => {
                let mut seq = s.serialize_seq(Some(m.len() * 2))?;
                for (k, v) in m {
                    let mut buf = Uuid::encode_buffer();
                    let upper: &str = k.hyphenated().encode_upper(&mut buf);
                    seq.serialize_element(upper)?;
                    seq.serialize_element(v)?;
                }
                seq.end()
            }
        }
    }

    pub fn deserialize<'de, V, D>(d: D) -> Result<Option<BTreeMap<Uuid, V>>, D::Error>
    where
        V: Deserialize<'de>,
        D: Deserializer<'de>,
    {
        struct MapOrPairs<V>(std::marker::PhantomData<V>);

        impl<'de, V: Deserialize<'de>> Visitor<'de> for MapOrPairs<V> {
            type Value = Option<BTreeMap<Uuid, V>>;

            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("null, alternating [uuid, value] array, or {uuid: value} map")
            }

            fn visit_none<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(None)
            }

            fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(None)
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut out = BTreeMap::new();
                while let Some(k_str) = seq.next_element::<String>()? {
                    let id = Uuid::parse_str(&k_str).map_err(de::Error::custom)?;
                    let val = seq
                        .next_element::<V>()?
                        .ok_or_else(|| de::Error::custom("odd number of elements in UUID map array"))?;
                    out.insert(id, val);
                }
                Ok(Some(out))
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut out = BTreeMap::new();
                while let Some((k_str, val)) = map.next_entry::<String, V>()? {
                    let id = Uuid::parse_str(&k_str).map_err(de::Error::custom)?;
                    out.insert(id, val);
                }
                Ok(Some(out))
            }
        }

        d.deserialize_any(MapOrPairs(std::marker::PhantomData))
    }
}

/// Recursively sorts all JSON object keys (matching Swift `JSONEncoder`'s `.sortedKeys` formatting)
/// so `.room` files saved by Windows produce clean, deterministic diffs with Mac saves.
pub fn to_sorted_pretty_json<T: Serialize>(value: &T) -> Result<String, serde_json::Error> {
    let val = serde_json::to_value(value)?;
    let sorted = sort_json_value(val);
    serde_json::to_string_pretty(&sorted)
}

fn sort_json_value(v: serde_json::Value) -> serde_json::Value {
    match v {
        serde_json::Value::Object(map) => {
            let mut entries: Vec<(String, serde_json::Value)> = map
                .into_iter()
                .map(|(k, v)| (k, sort_json_value(v)))
                .collect();
            entries.sort_by(|a, b| a.0.cmp(&b.0));
            let mut out = serde_json::Map::with_capacity(entries.len());
            for (k, v) in entries {
                out.insert(k, v);
            }
            serde_json::Value::Object(out)
        }
        serde_json::Value::Array(arr) => {
            serde_json::Value::Array(arr.into_iter().map(sort_json_value).collect())
        }
        other => other,
    }
}
