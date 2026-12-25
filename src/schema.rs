//! Schemas: validation and JSON Schema from one definition.

use std::{
    any::TypeId,
    borrow::Cow,
    collections::{BTreeMap, HashMap},
};

use serde::Serialize;
use serde_json::{Map, Value, json};

/// A type with a JSON Schema and constraints.
///
/// Usually derived through [`#[model]`](macro@crate::model).
pub trait Schema: 'static {
    /// Whether an object may leave the field out.
    const OPTIONAL: bool = false;

    /// The JSON Schema of this type.
    fn schema(registry: &mut Registry) -> Value;

    /// Reports violated constraints. The shape is already checked by serde.
    fn validate(&self, path: &mut Path, issues: &mut Vec<Issue>) {
        let _ = (path, issues);
    }
}

/// One violated constraint.
#[derive(Debug, Clone, Serialize)]
pub struct Issue {
    /// JSON pointer to the value, empty for the value as a whole.
    pub path: String,
    /// What is wrong with it.
    pub message: String,
}

/// The position of the value being validated.
#[derive(Debug, Default)]
pub struct Path(String);

impl Path {
    /// Enters a property or index.
    pub fn push(&mut self, segment: impl std::fmt::Display) {
        self.0.push('/');
        let segment = segment.to_string();
        self.0.push_str(&segment.replace('~', "~0").replace('/', "~1"));
    }

    /// Leaves the innermost property or index.
    pub fn pop(&mut self) {
        self.0.truncate(self.0.rfind('/').unwrap_or(0));
    }

    /// Records an issue at the current position.
    pub fn report(&self, issues: &mut Vec<Issue>, message: impl Into<String>) {
        issues.push(Issue { path: self.0.clone(), message: message.into() });
    }
}

/// Collects named schemas, which end up in `components` of the OpenAPI document.
#[derive(Debug, Default)]
pub struct Registry {
    names: HashMap<TypeId, String>,
    pub(crate) schemas: BTreeMap<String, Value>,
}

impl Registry {
    /// Registers the schema of `T` on first use and returns a
    /// reference to it.
    pub fn component<T: 'static>(
        &mut self,
        title: &str,
        build: impl FnOnce(&mut Self) -> Value,
    ) -> Value {
        let id = TypeId::of::<T>();
        if let Some(name) = self.names.get(&id) {
            return reference(name);
        }
        let mut name = title.to_owned();
        let mut n = 2;
        while self.schemas.contains_key(&name) {
            name = format!("{title}{n}");
            n += 1;
        }
        // Reserve the name first so that recursive types terminate.
        self.names.insert(id, name.clone());
        self.schemas.insert(name.clone(), Value::Null);
        let schema = build(self);
        self.schemas.insert(name.clone(), schema);
        reference(&name)
    }

    /// Follows references and looks through `Option`.
    pub(crate) fn resolve<'a>(&'a self, mut schema: &'a Value) -> &'a Value {
        // Bounded, as a type may refer to nothing but itself.
        for _ in 0..16 {
            let target = schema["$ref"].as_str().and_then(|r| r.rsplit('/').next());
            schema = match (target, optional(schema)) {
                (Some(name), _) => self.schemas.get(name).unwrap_or(&Value::Null),
                (None, Some(inner)) => inner,
                (None, None) => break,
            };
        }
        schema
    }
}

/// The schema inside of an `Option`'s.
pub(crate) fn optional(schema: &Value) -> Option<&Value> {
    match schema["anyOf"].as_array()?.as_slice() {
        [inner, null] if null["type"] == "null" => Some(inner),
        _ => None,
    }
}

fn reference(name: &str) -> Value {
    json!({ "$ref": format!("#/components/schemas/{name}") })
}

macro_rules! primitive {
    ($($ty:ty => $schema:tt),* $(,)?) => {$(
        impl Schema for $ty {
            fn schema(_: &mut Registry) -> Value {
                json!($schema)
            }
        }
    )*};
}
primitive! {
    String => { "type": "string" },
    &'static str => { "type": "string" },
    Cow<'static, str> => { "type": "string" },
    char => { "type": "string", "minLength": 1, "maxLength": 1 },
    bool => { "type": "boolean" },
    u8 => { "type": "integer", "minimum": 0, "maximum": 255 },
    u16 => { "type": "integer", "minimum": 0, "maximum": 65535 },
    u32 => { "type": "integer", "minimum": 0 },
    u64 => { "type": "integer", "minimum": 0 },
    usize => { "type": "integer", "minimum": 0 },
    i8 => { "type": "integer", "minimum": -128, "maximum": 127 },
    i16 => { "type": "integer", "minimum": -32768, "maximum": 32767 },
    i32 => { "type": "integer", "format": "int32" },
    i64 => { "type": "integer", "format": "int64" },
    isize => { "type": "integer" },
    f32 => { "type": "number", "format": "float" },
    f64 => { "type": "number", "format": "double" },
    Value => {},
    () => { "type": "null" },
}

impl<T: Schema> Schema for Option<T> {
    const OPTIONAL: bool = true;

    fn schema(registry: &mut Registry) -> Value {
        json!({ "anyOf": [T::schema(registry), { "type": "null" }] })
    }
    fn validate(&self, path: &mut Path, issues: &mut Vec<Issue>) {
        if let Some(value) = self {
            value.validate(path, issues);
        }
    }
}

impl<T: Schema> Schema for Box<T> {
    const OPTIONAL: bool = T::OPTIONAL;

    fn schema(registry: &mut Registry) -> Value {
        T::schema(registry)
    }
    fn validate(&self, path: &mut Path, issues: &mut Vec<Issue>) {
        (**self).validate(path, issues);
    }
}

impl<T: Schema> Schema for Vec<T> {
    fn schema(registry: &mut Registry) -> Value {
        json!({ "type": "array", "items": T::schema(registry) })
    }
    fn validate(&self, path: &mut Path, issues: &mut Vec<Issue>) {
        for (i, value) in self.iter().enumerate() {
            path.push(i);
            value.validate(path, issues);
            path.pop();
        }
    }
}

macro_rules! map {
    ($($ty:ident),*) => {$(
        impl<T: Schema> Schema for $ty<String, T> {
            fn schema(registry: &mut Registry) -> Value {
                json!({ "type": "object", "additionalProperties": T::schema(registry) })
            }
            fn validate(&self, path: &mut Path, issues: &mut Vec<Issue>) {
                for (key, value) in self {
                    path.push(key);
                    value.validate(path, issues);
                    path.pop();
                }
            }
        }
    )*};
}
map!(HashMap, BTreeMap);

/// The checks behind `#[t(...)]`.
///
/// Each works on a value or an `Option` of it; using one on the wrong kind of
/// type does not compile.
pub mod check {
    use std::{
        cmp::Ordering,
        net::{Ipv4Addr, Ipv6Addr},
    };

    use super::{Cow, Issue, Path};
    use crate::File;
    use regex::Regex;

    /// Text for length, pattern and format checks.
    #[diagnostic::on_unimplemented(message = "this constraint only works on text, not `{Self}`")]
    pub trait Text {
        /// The text, if present.
        fn text(&self) -> Option<&str>;
    }
    impl Text for String {
        fn text(&self) -> Option<&str> {
            Some(self)
        }
    }
    impl Text for Cow<'_, str> {
        fn text(&self) -> Option<&str> {
            Some(self)
        }
    }
    impl<T: Text> Text for Option<T> {
        fn text(&self) -> Option<&str> {
            self.as_ref()?.text()
        }
    }

    /// A number that keeps the precision of integers.
    #[derive(Debug, Clone, Copy)]
    pub enum Num {
        /// Any integer.
        Int(i128),
        /// Any floating point number.
        Float(f64),
    }

    impl std::fmt::Display for Num {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            match self {
                Self::Int(v) => v.fmt(f),
                Self::Float(v) => v.fmt(f),
            }
        }
    }

    impl PartialEq for Num {
        fn eq(&self, other: &Self) -> bool {
            self.partial_cmp(other) == Some(Ordering::Equal)
        }
    }

    impl PartialOrd for Num {
        fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
            let float = |num: &Self| match *num {
                Self::Int(v) => v as f64,
                Self::Float(v) => v,
            };
            match (self, other) {
                (Self::Int(a), Self::Int(b)) => a.partial_cmp(b),
                (a, b) => float(a).partial_cmp(&float(b)),
            }
        }
    }

    /// Numbers for range checks.
    #[diagnostic::on_unimplemented(message = "this constraint only works on numbers, not `{Self}`")]
    pub trait Number {
        /// The number, if present.
        fn number(&self) -> Option<Num>;
    }
    macro_rules! number {
        ($kind:ident $as:ty: $($ty:ty),*) => {$(
            impl Number for $ty {
                fn number(&self) -> Option<Num> {
                    Some(Num::$kind(*self as $as))
                }
            }
        )*};
    }
    number!(Int i128: u8, u16, u32, u64, usize, i8, i16, i32, i64, isize);
    number!(Float f64: f32, f64);
    impl<T: Number> Number for Option<T> {
        fn number(&self) -> Option<Num> {
            self.as_ref()?.number()
        }
    }

    /// Lists for item count checks.
    #[diagnostic::on_unimplemented(message = "this constraint only works on lists, not `{Self}`")]
    pub trait Items {
        /// The number of items, if present.
        fn items(&self) -> Option<usize>;
    }
    impl<T> Items for Vec<T> {
        fn items(&self) -> Option<usize> {
            Some(self.len())
        }
    }
    impl<T: Items> Items for Option<T> {
        fn items(&self) -> Option<usize> {
            self.as_ref()?.items()
        }
    }

    /// Uploads for size and type checks.
    #[diagnostic::on_unimplemented(message = "this constraint only works on files, not `{Self}`")]
    pub trait Uploads {
        /// The files, if any.
        fn files(&self) -> &[File];
    }
    impl Uploads for File {
        fn files(&self) -> &[File] {
            std::slice::from_ref(self)
        }
    }
    impl Uploads for Vec<File> {
        fn files(&self) -> &[File] {
            self
        }
    }
    impl<T: Uploads> Uploads for Option<T> {
        fn files(&self) -> &[File] {
            self.as_ref().map_or(&[], T::files)
        }
    }

    type Issues = Vec<Issue>;

    /// No file with more than `max` bytes.
    pub fn max_size(value: &impl Uploads, max: usize, path: &Path, issues: &mut Issues) {
        if value.files().iter().any(|file| file.data.len() > max) {
            path.report(issues, format!("must have at most {max} bytes"));
        }
    }

    /// Only files claiming to be of a type like `image/png` or `image/*`.
    pub fn content_type(value: &impl Uploads, wanted: &str, path: &Path, issues: &mut Issues) {
        let fits = |file: &File| {
            let found = file.content_type.as_deref().unwrap_or_default();
            let found = found.split(';').next().unwrap_or_default().trim().to_ascii_lowercase();
            match wanted.strip_suffix('*') {
                Some(prefix) => found.starts_with(prefix),
                None => found == wanted,
            }
        };
        if !value.files().iter().all(fits) {
            path.report(issues, format!("must be of type {wanted}"));
        }
    }

    /// At least `min` characters.
    pub fn min_length(value: &impl Text, min: usize, path: &Path, issues: &mut Issues) {
        if value.text().is_some_and(|v| v.chars().count() < min) {
            path.report(issues, format!("must have at least {min} characters"));
        }
    }

    /// At most `max` characters.
    pub fn max_length(value: &impl Text, max: usize, path: &Path, issues: &mut Issues) {
        if value.text().is_some_and(|v| v.chars().count() > max) {
            path.report(issues, format!("must have at most {max} characters"));
        }
    }

    /// At least `min` items.
    pub fn min_items(value: &impl Items, min: usize, path: &Path, issues: &mut Issues) {
        if value.items().is_some_and(|v| v < min) {
            path.report(issues, format!("must have at least {min} items"));
        }
    }

    /// At most `max` items.
    pub fn max_items(value: &impl Items, max: usize, path: &Path, issues: &mut Issues) {
        if value.items().is_some_and(|v| v > max) {
            path.report(issues, format!("must have at most {max} items"));
        }
    }

    /// Greater than or equal to `min`.
    pub fn minimum(value: &impl Number, min: Num, path: &Path, issues: &mut Issues) {
        if value.number().is_some_and(|v| {
            !matches!(v.partial_cmp(&min), Some(Ordering::Greater | Ordering::Equal))
        }) {
            path.report(issues, format!("must be at least {min}"));
        }
    }

    /// Less than or equal to `max`.
    pub fn maximum(value: &impl Number, max: Num, path: &Path, issues: &mut Issues) {
        if value
            .number()
            .is_some_and(|v| !matches!(v.partial_cmp(&max), Some(Ordering::Less | Ordering::Equal)))
        {
            path.report(issues, format!("must be at most {max}"));
        }
    }

    /// Contains a match of `pattern`.
    pub fn pattern(value: &impl Text, pattern: &Regex, path: &Path, issues: &mut Issues) {
        if value.text().is_some_and(|v| !pattern.is_match(v)) {
            path.report(issues, format!("must match `{pattern}`"));
        }
    }

    /// Follows a well-known format.
    pub fn format(value: &impl Text, format: &str, path: &Path, issues: &mut Issues) {
        let Some(text) = value.text() else { return };
        let valid = match format {
            "email" => is_email(text),
            "uuid" => is_uuid(text),
            "uri" => is_uri(text),
            "date" => is_date(text),
            "date-time" => is_date_time(text),
            "ipv4" => text.parse::<Ipv4Addr>().is_ok(),
            "ipv6" => text.parse::<Ipv6Addr>().is_ok(),
            _ => true,
        };
        if !valid {
            path.report(issues, format!("must be a valid {format}"));
        }
    }

    /// An absolute URI. Only checks the scheme and the character set.
    fn is_uri(text: &str) -> bool {
        text.split_once(':').is_some_and(|(scheme, rest)| {
            scheme.starts_with(|c: char| c.is_ascii_alphabetic())
                && scheme.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
                && !rest.is_empty()
                && rest.chars().all(|c| c.is_ascii_graphic() && !"\"<>\\^`{|}".contains(c))
        })
    }

    fn is_email(text: &str) -> bool {
        let Some((local, domain)) = text.rsplit_once('@') else { return false };
        let local_ok = !local.is_empty()
            && local.len() <= 64
            && !local.starts_with('.')
            && !local.ends_with('.')
            && !local.contains("..")
            && local.chars().all(|c| c.is_alphanumeric() || "!#$%&'*+/=?^_`{|}~.-".contains(c));
        let domain_ok = domain.contains('.')
            && domain.len() <= 253
            && domain.split('.').all(|label| {
                !label.is_empty()
                    && !label.starts_with('-')
                    && !label.ends_with('-')
                    && label.chars().all(|c| c.is_alphanumeric() || c == '-')
            });
        local_ok && domain_ok
    }

    fn is_uuid(text: &str) -> bool {
        text.len() == 36
            && text.bytes().enumerate().all(|(i, b)| match i {
                8 | 13 | 18 | 23 => b == b'-',
                _ => b.is_ascii_hexdigit(),
            })
    }

    /// Reads digits in the given layout, where `0` stands for any digit.
    fn has_layout(text: &str, layout: &str) -> bool {
        text.len() == layout.len()
            && text.bytes().zip(layout.bytes()).all(|(b, l)| match l {
                b'0' => b.is_ascii_digit(),
                _ => b == l,
            })
    }

    fn is_date(text: &str) -> bool {
        if !has_layout(text, "0000-00-00") {
            return false;
        }
        let part = |range: std::ops::Range<usize>| text[range].parse::<u32>().unwrap_or(0);
        let (year, month, day) = (part(0..4), part(5..7), part(8..10));
        let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
        let days = match month {
            2 => 28 + u32::from(leap),
            4 | 6 | 9 | 11 => 30,
            1..=12 => 31,
            _ => 0,
        };
        (1..=days).contains(&day)
    }

    /// RFC 3339, with leap seconds.
    fn is_date_time(text: &str) -> bool {
        let clock =
            |t: &str, layout: &str| has_layout(t, layout) && t[0..2] < *"24" && t[3..5] < *"60";
        let Some((date, rest)) = text.split_once(['T', 't', ' ']) else { return false };
        let Some(split) = rest.find(['Z', 'z', '+', '-']) else { return false };
        let (time, zone) = rest.split_at(split);
        let (time, fraction) = match time.split_once('.') {
            Some((time, fraction)) => (time, Some(fraction)),
            None => (time, None),
        };
        is_date(date)
            && clock(time, "00:00:00")
            && time[6..8] <= *"60"
            && fraction.is_none_or(|f| !f.is_empty() && f.bytes().all(|b| b.is_ascii_digit()))
            && (zone.eq_ignore_ascii_case("z") || clock(&zone[1..], "00:00"))
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn formats() {
            let ok = |format: &str, text: &str| {
                let mut issues = Vec::new();
                super::format(&text.to_owned(), format, &Path::default(), &mut issues);
                issues.is_empty()
            };
            assert!(ok("email", "a.b+c@example.co.uk"));
            for bad in ["", "a", "a@", "@b.c", "a@b", "a b@c.de", "a@b..c", "a@@b.c"] {
                assert!(!ok("email", bad), "{bad}");
            }
            assert!(ok("uuid", "123e4567-e89b-12d3-a456-426614174000"));
            assert!(!ok("uuid", "123e4567e89b12d3a456426614174000"));
            assert!(ok("uri", "https://example.com/a?b"));
            assert!(ok("uri", "mailto:a@b.c"));
            for bad in ["/a", "https://a b", "1a:b", "a:"] {
                assert!(!ok("uri", bad), "{bad}");
            }
            assert!(ok("date", "2024-02-29"));
            assert!(!ok("date", "2023-02-29"));
            assert!(!ok("date", "2023-13-01"));
            assert!(ok("date-time", "2024-02-29T23:59:60.123Z"));
            assert!(ok("date-time", "2024-02-29T23:59:00+02:00"));
            for bad in [
                "2024-02-29",
                "2024-02-29T24:00:00Z",
                "2024-02-29T10:00:00",
                "2024-02-29T10:00:00é+",
            ] {
                assert!(!ok("date-time", bad), "{bad}");
            }
        }
    }
}

/// Sets `key` on a schema object.
#[doc(hidden)]
pub fn put(schema: &mut Value, key: &str, value: impl Into<Value>) {
    if let Value::Object(map) = schema {
        map.insert(key.to_owned(), value.into());
    }
}

/// Alternatives.
#[doc(hidden)]
pub fn one_of(schemas: Vec<Value>) -> Value {
    json!({ "oneOf": schemas })
}

/// An externally tagged enum variant.
#[doc(hidden)]
pub fn keyed(key: &str, inner: Value) -> Value {
    json!({ "type": "object", "properties": { key: inner }, "required": [key] })
}

/// An internally tagged enum variant.
#[doc(hidden)]
pub fn tagged(inner: Option<Value>, tag: &str, name: &str) -> Value {
    let marker = json!({
        "type": "object",
        "properties": { tag: { "const": name } },
        "required": [tag],
    });
    match inner {
        Some(inner) => json!({ "allOf": [marker, inner] }),
        None => marker,
    }
}

/// Builds the schema of a struct.
#[doc(hidden)]
#[derive(Default)]
pub struct Object {
    properties: Map<String, Value>,
    required: Vec<Value>,
}

impl Object {
    /// Adds a property.
    pub fn property(&mut self, name: &str, schema: Value, required: bool) {
        self.properties.insert(name.to_owned(), schema);
        if required {
            self.required.push(name.into());
        }
    }

    /// The finished schema.
    pub fn finish(self) -> Value {
        let mut schema = json!({ "type": "object", "properties": self.properties });
        if !self.required.is_empty() {
            put(&mut schema, "required", self.required);
        }
        schema
    }
}
