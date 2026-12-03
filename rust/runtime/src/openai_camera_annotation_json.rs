//! Preserve JavaScript's saved annotation property ordering for shared inference keys.

use ferry_application::js_number_text::number_to_string;
use serde::{
    Deserialize, Deserializer,
    de::{Error, MapAccess, SeqAccess, Visitor},
};
use std::fmt;

/// Canonical JSON.stringify bytes for one statically sourced annotation value.
pub(super) struct Canonical(pub(super) String);

impl<'de> Deserialize<'de> for Canonical {
    /// retain the source order before a conventional map representation can reorder it
    fn deserialize<D: Deserializer<'de>>(reader: D) -> Result<Self, D::Error> {
        reader.deserialize_any(Json)
    }
}

struct Json;

impl<'de> Visitor<'de> for Json {
    type Value = Canonical;

    /// accept only reviewed JSON values
    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("saved annotation JSON")
    }

    /// preserve null
    fn visit_unit<E: Error>(self) -> Result<Canonical, E> {
        Ok(Canonical("null".into()))
    }

    /// preserve booleans
    fn visit_bool<E: Error>(self, value: bool) -> Result<Canonical, E> {
        Ok(Canonical(value.to_string()))
    }

    /// match existing JavaScript Number precision
    fn visit_i64<E: Error>(self, value: i64) -> Result<Canonical, E> {
        self.visit_f64(value as f64)
    }

    /// match existing JavaScript Number precision
    fn visit_u64<E: Error>(self, value: u64) -> Result<Canonical, E> {
        self.visit_f64(value as f64)
    }

    /// preserve ECMAScript serialization of normalized coordinates
    fn visit_f64<E: Error>(self, value: f64) -> Result<Canonical, E> {
        number_to_string(value)
            .map(|text| Canonical(text.as_str().to_owned()))
            .map_err(|_| E::custom("invalid saved annotation number"))
    }

    /// normalize quote and character escapes like JSON.stringify
    fn visit_str<E: Error>(self, value: &str) -> Result<Canonical, E> {
        serde_json::to_string(value)
            .map(Canonical)
            .map_err(E::custom)
    }

    /// preserve array order without normalizing marker or polygon order
    fn visit_seq<A: SeqAccess<'de>>(self, mut values: A) -> Result<Canonical, A::Error> {
        let mut result = "[".to_owned();
        // append each canonical value in its original array position
        while let Some(Canonical(value)) = values.next_element()? {
            if result.len() > 1 {
                result.push(',');
            }
            result.push_str(&value);
        }
        result.push(']');
        Ok(Canonical(result))
    }

    /// preserve own enumerable object order including JavaScript's integer prefix rule
    fn visit_map<A: MapAccess<'de>>(self, mut values: A) -> Result<Canonical, A::Error> {
        let mut fields: Vec<(String, Canonical)> = Vec::new();
        // replace a duplicated key without changing the original ordering
        while let Some((key, value)) = values.next_entry::<String, Canonical>()? {
            if let Some(existing) = fields.iter_mut().find(|(prior, _)| prior == &key) {
                existing.1 = value;
            } else {
                fields.push((key, value));
            }
        }
        // stable sorting keeps all non-index keys in their original insertion order
        fields.sort_by_key(|(key, _)| object_index(key).unwrap_or(u32::MAX));
        let mut result = "{".to_owned();
        // encode keys and append only already checked canonical JSON values
        for (key, value) in fields {
            if result.len() > 1 {
                result.push(',');
            }
            result.push_str(&serde_json::to_string(&key).map_err(A::Error::custom)?);
            result.push(':');
            result.push_str(&value.0);
        }
        result.push('}');
        Ok(Canonical(result))
    }
}

/// match JSON.stringify's array-index property definition
fn object_index(key: &str) -> Option<u32> {
    let index = key.parse::<u32>().ok()?;
    (index != u32::MAX && index.to_string() == key).then_some(index)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// match JavaScript insertion order and normalized coordinate spelling
    #[test]
    fn preserves_object_order_and_numbers() {
        let parsed: Canonical =
            serde_json::from_str(r#"{"z":-0e0,"12":0.100,"0":[3.0,1e-7],"first":0.22,"z":4}"#)
                .unwrap();
        assert_eq!(parsed.0, r#"{"0":[3,1e-7],"12":0.1,"z":4,"first":0.22}"#);
    }
}
