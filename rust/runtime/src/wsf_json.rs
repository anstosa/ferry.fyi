//! Decode bounded provider JSON into the existing typed WSF projection view.

use ferry_application::{
    jobs::wsf_job_json_provider::{WsfJobJsonDocument, WsfJobJsonParser},
    js_json_text::{Json, Kind},
};
use serde::de::{self, DeserializeSeed, MapAccess, SeqAccess, Visitor};
use std::{collections::BTreeMap, fmt};

const MAX_NODES: usize = 262_144;

enum Value {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<usize>),
    Object(BTreeMap<String, usize>),
}

pub(super) struct Document(Vec<Value>);

impl Json for Document {
    type Node = usize;

    /// Project one allocated JSON node without coercing strings or nullable fields.
    fn kind(&self, node: usize) -> Kind<'_> {
        match &self.0[node] {
            Value::Null => Kind::Null,
            Value::Bool(value) => Kind::Bool(*value),
            Value::Number(value) => Kind::Number(*value),
            Value::String(value) => Kind::String(value),
            Value::Array(_) => Kind::Array,
            Value::Object(_) => Kind::Object,
        }
    }

    /// Avoid interpreting prototype keys as inherited fields.
    fn field(&self, node: usize, name: &str) -> Option<usize> {
        match &self.0[node] {
            Value::Object(fields) => fields.get(name).copied(),
            _ => None,
        }
    }

    /// Lend the original dense array length.
    fn array_len(&self, node: usize) -> Option<usize> {
        match &self.0[node] {
            Value::Array(items) => Some(items.len()),
            _ => None,
        }
    }

    /// Check bounds before selecting the indexed item.
    fn array_item(&self, node: usize, index: usize) -> Option<usize> {
        match &self.0[node] {
            Value::Array(items) => items.get(index).copied(),
            _ => None,
        }
    }
}

struct Insert<'a>(&'a mut Vec<Value>);

impl Insert<'_> {
    /// Enforce the node budget while decoding rather than after allocating a tree.
    fn store<E: de::Error>(&mut self, value: Value) -> Result<usize, E> {
        let id = self.0.len();
        // count even values that will be overwritten by a duplicate field
        if id >= MAX_NODES {
            return Err(E::custom("WSF JSON node limit"));
        }
        self.0.push(value);
        Ok(id)
    }
}

impl<'de> DeserializeSeed<'de> for Insert<'_> {
    type Value = usize;

    /// Allocate one syntax node without constructing a second generic tree.
    fn deserialize<D: de::Deserializer<'de>>(self, source: D) -> Result<usize, D::Error> {
        source.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Insert<'_> {
    type Value = usize;

    /// Keep parsing diagnostics independent of provider data.
    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a WSF JSON value")
    }

    /// Preserve explicit null as a stored node.
    fn visit_unit<E: de::Error>(mut self) -> Result<usize, E> {
        self.store(Value::Null)
    }

    /// Keep flags typed.
    fn visit_bool<E: de::Error>(mut self, value: bool) -> Result<usize, E> {
        self.store(Value::Bool(value))
    }

    /// Preserve binary64 at the same point as JavaScript JSON decoding.
    fn visit_f64<E: de::Error>(mut self, value: f64) -> Result<usize, E> {
        self.store(Value::Number(value))
    }

    /// Normalize signed integers to the provider's JSON number type.
    fn visit_i64<E: de::Error>(self, value: i64) -> Result<usize, E> {
        self.visit_f64(value as f64)
    }

    /// Normalize unsigned integers without narrowing through a signed type.
    fn visit_u64<E: de::Error>(self, value: u64) -> Result<usize, E> {
        self.visit_f64(value as f64)
    }

    /// Keep only the decoded string.
    fn visit_str<E: de::Error>(mut self, value: &str) -> Result<usize, E> {
        self.store(Value::String(value.to_owned()))
    }

    /// Keep dense provider order and recurse under the same allocation budget.
    fn visit_seq<A: SeqAccess<'de>>(mut self, mut source: A) -> Result<usize, A::Error> {
        let mut array = Vec::new();
        // retain positions even for explicit null entries
        while let Some(id) = source.next_element_seed(Insert(self.0))? {
            array.push(id);
        }
        self.store(Value::Array(array))
    }

    /// A repeated own key resolves to its last decoded value, as in JSON.parse.
    fn visit_map<A: MapAccess<'de>>(mut self, mut source: A) -> Result<usize, A::Error> {
        let mut fields = BTreeMap::new();
        // projectors request named fields and never depend on map enumeration order
        while let Some(key) = source.next_key::<String>()? {
            fields.insert(key, source.next_value_seed(Insert(self.0))?);
        }
        self.store(Value::Object(fields))
    }
}

pub(super) struct Parser;

impl WsfJobJsonParser for Parser {
    type Error = ();
    type Node = usize;
    type View<'body> = Document;

    /// Decode only syntax and discard payload-bearing diagnostics.
    fn decode(&mut self, bytes: &[u8]) -> Result<WsfJobJsonDocument<Document>, Self::Error> {
        let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
        let text = String::from_utf8_lossy(bytes);
        let mut syntax = serde_json::Deserializer::from_str(&text);
        let mut values = Vec::new();
        let root = Insert(&mut values)
            .deserialize(&mut syntax)
            .map_err(|_| ())?;
        syntax.end().map_err(|_| ())?;
        Ok(WsfJobJsonDocument::new(Document(values), root))
    }
}
