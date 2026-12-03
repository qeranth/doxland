use std::cell::Cell;
use std::fmt;

use serde::de::{self, DeserializeSeed, Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Number, Value};

use crate::error::{ApiError, FieldErrors};

pub const MAX_NODES: usize = 1024;
pub const MAX_DEPTH: usize = 16;
pub const MAX_KEY_BYTES: usize = 64;
const FIELD_NAME_MAX_BYTES: usize = 32;
const UNKNOWN_FIELD: &str = "unknown";

#[derive(Clone, Copy)]
struct Strict<'b> {
    nodes: &'b Cell<usize>,
    depth: usize,
}

impl Strict<'_> {
    fn child(self) -> Self {
        Strict {
            nodes: self.nodes,
            depth: self.depth + 1,
        }
    }
}

impl<'de> DeserializeSeed<'de> for Strict<'_> {
    type Value = Value;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Value, D::Error> {
        let left = self.nodes.get();
        if left == 0 || self.depth > MAX_DEPTH {
            return Err(de::Error::custom("document exceeds the structure limits"));
        }
        self.nodes.set(left - 1);
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Strict<'_> {
    type Value = Value;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a bounded JSON value without duplicate object keys")
    }

    fn visit_bool<E: de::Error>(self, v: bool) -> Result<Value, E> {
        Ok(Value::Bool(v))
    }

    fn visit_i64<E: de::Error>(self, v: i64) -> Result<Value, E> {
        Ok(Value::Number(v.into()))
    }

    fn visit_u64<E: de::Error>(self, v: u64) -> Result<Value, E> {
        Ok(Value::Number(v.into()))
    }

    fn visit_f64<E: de::Error>(self, v: f64) -> Result<Value, E> {
        Number::from_f64(v)
            .map(Value::Number)
            .ok_or_else(|| E::custom("non-finite number"))
    }

    fn visit_str<E: de::Error>(self, v: &str) -> Result<Value, E> {
        Ok(Value::String(v.to_owned()))
    }

    fn visit_string<E: de::Error>(self, v: String) -> Result<Value, E> {
        Ok(Value::String(v))
    }

    fn visit_unit<E: de::Error>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_none<E: de::Error>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Value, A::Error> {
        let mut items = Vec::new();
        while let Some(item) = seq.next_element_seed(self.child())? {
            items.push(item);
        }
        Ok(Value::Array(items))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut access: A) -> Result<Value, A::Error> {
        let mut map = Map::new();
        while let Some(key) = access.next_key::<String>()? {
            if key.len() > MAX_KEY_BYTES {
                return Err(de::Error::custom("object key too long"));
            }
            if map.contains_key(&key) {
                return Err(de::Error::custom("duplicate key"));
            }
            let value = access.next_value_seed(self.child())?;
            map.insert(key, value);
        }
        Ok(Value::Object(map))
    }
}

pub fn parse(body: &[u8]) -> Result<Value, ApiError> {
    let nodes = Cell::new(MAX_NODES);
    let mut deserializer = serde_json::Deserializer::from_slice(body);
    let value = Strict {
        nodes: &nodes,
        depth: 0,
    }
    .deserialize(&mut deserializer)
    .map_err(|_| ApiError::invalid_json())?;
    deserializer.end().map_err(|_| ApiError::invalid_json())?;
    Ok(value)
}

fn reported_name(key: &str) -> &str {
    let mut bytes = key.bytes();
    let identifier = key.len() <= FIELD_NAME_MAX_BYTES
        && bytes.next().is_some_and(|b| b.is_ascii_lowercase())
        && bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
    if identifier { key } else { UNKNOWN_FIELD }
}

#[derive(Debug, Default)]
pub struct Problems(FieldErrors);

impl Problems {
    pub fn add(&mut self, field: &str, code: &'static str) {
        let codes = self.0.entry(field.to_owned()).or_default();
        if !codes.contains(&code) {
            codes.push(code);
        }
    }

    pub fn has(&self, field: &str) -> bool {
        self.0.contains_key(field)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn parse<T>(
        &mut self,
        raw: Option<String>,
        field: &str,
        code: &'static str,
        parse: impl FnOnce(&str) -> Option<T>,
    ) -> Option<T> {
        let parsed = parse(&raw?);
        if parsed.is_none() {
            self.add(field, code);
        }
        parsed
    }

    pub fn clean(
        &mut self,
        raw: Option<String>,
        field: &str,
        check: impl FnOnce(&str) -> Result<String, &'static str>,
    ) -> Option<String> {
        match check(&raw?) {
            Ok(clean) => Some(clean),
            Err(code) => {
                self.add(field, code);
                None
            }
        }
    }

    pub fn check(self) -> Result<(), ApiError> {
        if self.0.is_empty() {
            Ok(())
        } else {
            Err(ApiError::validation(self.0))
        }
    }
}

#[derive(Debug, Default)]
pub struct Obj {
    map: Map<String, Value>,
    problems: Problems,
}

impl Obj {
    pub fn parse(body: &[u8]) -> Result<Obj, ApiError> {
        match parse(body)? {
            Value::Object(map) => Ok(Obj::from_map(map)),
            _ => Err(ApiError::field("body", "invalid")),
        }
    }

    pub fn from_map(map: Map<String, Value>) -> Obj {
        Obj {
            map,
            problems: Problems::default(),
        }
    }

    pub fn present(&self, key: &str) -> bool {
        self.map.get(key).is_some_and(|value| !value.is_null())
    }

    #[must_use]
    pub fn split_off(&mut self, keys: &[&str]) -> Obj {
        let mut map = Map::new();
        for key in keys {
            if let Some((name, value)) = self.map.remove_entry(*key) {
                map.insert(name, value);
            }
        }
        Obj::from_map(map)
    }

    pub fn filled_array(&self, key: &str) -> bool {
        self.map
            .get(key)
            .and_then(Value::as_array)
            .is_some_and(|items| !items.is_empty())
    }

    fn take(&mut self, key: &'static str) -> Option<Value> {
        let value = self.map.remove(key);
        if value.is_none() {
            self.problems.add(key, "required");
        }
        value
    }

    fn invalid<T>(&mut self, key: &'static str) -> Option<T> {
        self.problems.add(key, "invalid");
        None
    }

    pub fn string(&mut self, key: &'static str) -> Option<String> {
        match self.take(key)? {
            Value::String(s) => Some(s),
            _ => self.invalid(key),
        }
    }

    pub fn nullable_string(&mut self, key: &'static str) -> Option<Option<String>> {
        match self.take(key)? {
            Value::String(s) => Some(Some(s)),
            Value::Null => Some(None),
            _ => self.invalid(key),
        }
    }

    pub fn boolean(&mut self, key: &'static str) -> Option<bool> {
        match self.take(key)? {
            Value::Bool(b) => Some(b),
            _ => self.invalid(key),
        }
    }

    pub fn nullable_object(&mut self, key: &'static str) -> Option<Option<Obj>> {
        match self.take(key)? {
            Value::Object(map) => Some(Some(Obj::from_map(map))),
            Value::Null => Some(None),
            _ => self.invalid(key),
        }
    }

    pub fn array(&mut self, key: &'static str) -> Option<Vec<Value>> {
        match self.take(key)? {
            Value::Array(items) => Some(items),
            _ => self.invalid(key),
        }
    }

    fn member(&mut self, key: &'static str, required: bool) -> Option<Value> {
        match self.map.remove(key) {
            Some(value) => Some(value),
            None if required => {
                self.problems.add(key, "required");
                None
            }
            None => Some(Value::Null),
        }
    }

    pub fn nullable_string_member(
        &mut self,
        key: &'static str,
        required: bool,
    ) -> Option<Option<String>> {
        match self.member(key, required)? {
            Value::String(s) => Some(Some(s)),
            Value::Null => Some(None),
            _ => self.invalid(key),
        }
    }

    pub fn nullable_integer_member(
        &mut self,
        key: &'static str,
        required: bool,
    ) -> Option<Option<i64>> {
        match self.member(key, required)? {
            Value::Number(n) if n.is_i64() => n.as_i64().map(Some),
            Value::Number(n) if n.is_u64() => self.invalid(key),
            Value::Null => Some(None),
            _ => self.invalid(key),
        }
    }

    pub fn nullable_object_member(
        &mut self,
        key: &'static str,
        required: bool,
    ) -> Option<Option<Obj>> {
        match self.member(key, required)? {
            Value::Object(map) => Some(Some(Obj::from_map(map))),
            Value::Null => Some(None),
            _ => self.invalid(key),
        }
    }

    pub fn nullable_map_member(
        &mut self,
        key: &'static str,
        required: bool,
    ) -> Option<Option<Map<String, Value>>> {
        match self.member(key, required)? {
            Value::Object(map) => Some(Some(map)),
            Value::Null => Some(None),
            _ => self.invalid(key),
        }
    }

    pub fn integer(&mut self, key: &'static str) -> Option<i64> {
        match self.take(key)? {
            Value::Number(n) if n.is_i64() => n.as_i64(),
            _ => self.invalid(key),
        }
    }

    pub fn nullable_integer(&mut self, key: &'static str) -> Option<Option<i64>> {
        self.nullable_integer_member(key, true)
    }

    pub fn fail(&mut self, key: &str, code: &'static str) {
        self.problems.add(key, code);
    }

    pub fn finish(mut self) -> Problems {
        for key in self.map.keys() {
            self.problems.add(reported_name(key), "invalid");
        }
        self.problems
    }

    pub fn into_problems(self) -> Problems {
        self.problems
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reported_field_names_are_short_lowercase_identifiers_or_unknown() {
        let longest = "a".repeat(FIELD_NAME_MAX_BYTES);
        assert_eq!(reported_name("title"), "title");
        assert_eq!(reported_name("e2e_root"), "e2e_root");
        assert_eq!(reported_name(&longest), longest);
        for refused in [
            String::new(),
            "a".repeat(FIELD_NAME_MAX_BYTES + 1),
            "Title".to_owned(),
            "1st".to_owned(),
            "_x".to_owned(),
            "with space".to_owned(),
            "dash-ed".to_owned(),
            "ünicode".to_owned(),
        ] {
            assert_eq!(reported_name(&refused), UNKNOWN_FIELD, "{refused}");
        }
    }

    #[test]
    fn rejects_duplicate_keys_at_any_depth() {
        assert!(parse(br#"{"a":1,"a":2}"#).is_err());
        assert!(parse(br#"{"a":{"b":1,"b":1}}"#).is_err());
        assert!(parse(br#"[{"x":1},{"x":1,"x":2}]"#).is_err());
        assert!(parse(br#"{"a":{"b":1},"b":{"a":1}}"#).is_ok());
    }

    #[test]
    fn rejects_malformed_documents() {
        for body in [
            &b""[..],
            b"{",
            b"{\"a\":1} x",
            b"{\"a\":\"\\ud800\"}",
            b"\xff",
            b"{'a':1}",
            b"NaN",
        ] {
            assert!(parse(body).is_err(), "{body:?}");
        }
    }

    #[test]
    fn object_extraction_reports_field_codes() {
        let mut obj = Obj::parse(br#"{"title":5,"extra":true,"flag":false,"opt":null}"#).unwrap();
        assert_eq!(obj.string("title"), None);
        assert_eq!(obj.boolean("flag"), Some(false));
        assert_eq!(obj.nullable_string("opt"), Some(None));
        assert_eq!(obj.string("content"), None);
        let problems = obj.finish();
        let error = problems.check().unwrap_err();
        assert_eq!(error.code(), "validation_failed");
    }

    #[test]
    fn optional_members_read_as_null_when_absent() {
        let mut obj =
            Obj::parse(br#"{"n":3,"f":1.5,"big":18446744073709551615,"o":{"a":1}}"#).unwrap();
        assert_eq!(obj.nullable_integer_member("n", true), Some(Some(3)));
        assert_eq!(obj.nullable_integer_member("f", true), None);
        assert_eq!(obj.nullable_integer_member("big", true), None);
        assert_eq!(obj.nullable_integer_member("missing", false), Some(None));
        assert!(obj.nullable_object_member("o", true).unwrap().is_some());
        assert_eq!(obj.nullable_string_member("absent", false), Some(None));
        let problems = obj.finish();
        assert!(problems.has("f") && problems.has("big"));
        assert!(!problems.has("missing") && !problems.has("absent"));
        let mut strict = Obj::parse(b"{}").unwrap();
        assert_eq!(strict.nullable_integer_member("n", true), None);
        assert!(strict.finish().has("n"));
    }

    #[test]
    fn non_objects_are_validation_errors() {
        let error = Obj::parse(b"[]").unwrap_err();
        assert_eq!(error.code(), "validation_failed");
        let error = Obj::parse(b"not json").unwrap_err();
        assert_eq!(error.code(), "invalid_json");
    }

    fn array_of(count: usize) -> Vec<u8> {
        let mut body = b"{\"content\":[".to_vec();
        for index in 0..count {
            if index > 0 {
                body.push(b',');
            }
            body.push(b'0');
        }
        body.extend_from_slice(b"]}");
        body
    }

    #[test]
    fn node_budget_bounds_the_value_tree() {
        assert!(parse(&array_of(MAX_NODES - 2)).is_ok());
        assert_eq!(
            parse(&array_of(MAX_NODES - 1)).unwrap_err().code(),
            "invalid_json"
        );
        assert_eq!(
            parse(&array_of(6_000_000)).unwrap_err().code(),
            "invalid_json"
        );
        let objects = format!(
            "[{}]",
            (0..MAX_NODES).map(|_| "{}").collect::<Vec<_>>().join(",")
        );
        assert_eq!(
            parse(objects.as_bytes()).unwrap_err().code(),
            "invalid_json"
        );
    }

    #[test]
    fn nesting_depth_is_bounded() {
        let nested = |depth: usize| format!("{}{}", "[".repeat(depth), "]".repeat(depth));
        assert!(parse(nested(MAX_DEPTH + 1).as_bytes()).is_ok());
        assert_eq!(
            parse(nested(MAX_DEPTH + 2).as_bytes()).unwrap_err().code(),
            "invalid_json"
        );
        assert_eq!(
            parse(nested(100_000).as_bytes()).unwrap_err().code(),
            "invalid_json"
        );
    }

    #[test]
    fn object_keys_are_bounded() {
        let key = "k".repeat(MAX_KEY_BYTES);
        assert!(parse(format!(r#"{{"{key}":1}}"#).as_bytes()).is_ok());
        assert_eq!(
            parse(format!(r#"{{"{key}x":1}}"#).as_bytes())
                .unwrap_err()
                .code(),
            "invalid_json"
        );
    }

    #[test]
    fn unknown_member_names_are_never_reflected_verbatim() {
        let body = br#"{"extra":1,"<script>":2,"Upper":3,"9lives":4,"a_name_that_is_far_too_long_for_a_field":5}"#;
        let problems = Obj::parse(body).unwrap().finish();
        let fields: Vec<&str> = problems.0.keys().map(String::as_str).collect();
        assert_eq!(fields, ["extra", UNKNOWN_FIELD]);
        assert_eq!(problems.0[UNKNOWN_FIELD], ["invalid"]);
    }
}
