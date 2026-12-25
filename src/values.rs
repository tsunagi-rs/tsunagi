//! Deserializes text pairs (query, path parameters, headers, forms), turning
//! the text into whatever type the target asks for.

use std::{borrow::Cow, collections::HashMap};

use serde::{
    Deserialize,
    de::{
        self, DeserializeOwned, DeserializeSeed, Deserializer, IntoDeserializer, MapAccess,
        SeqAccess, Unexpected, Visitor,
        value::{Error, SeqDeserializer},
    },
    forward_to_deserialize_any,
};

use crate::{
    Error as AppError, File, Schema, file,
    schema::{Issue, Path},
};

/// A value as it was sent.
pub(crate) enum Raw<'a> {
    Text(Cow<'a, str>),
    File(&'a File),
}

pub(crate) type Pair<'a> = (Cow<'a, str>, Raw<'a>);

/// Splits a query string or URL-encoded form.
pub(crate) fn parse_form(text: &[u8]) -> Vec<Pair<'_>> {
    form_urlencoded::parse(text).map(|(key, value)| (key, Raw::Text(value))).collect()
}

/// Reads a `T` from pairs. A `T` that is not a struct or map gets the first value.
pub(crate) fn from_pairs<T: DeserializeOwned + Schema>(
    on: &str,
    pairs: &[Pair<'_>],
) -> Result<T, AppError> {
    read(on, Pairs(pairs))
}

/// Reads a `T` from a single piece of text.
pub(crate) fn from_text<T: DeserializeOwned + Schema>(on: &str, text: &str) -> Result<T, AppError> {
    read(on, Text(vec![Item::Text(text)]))
}

/// Deserializes and validates.
pub(crate) fn read<'de, T, D>(on: &str, deserializer: D) -> Result<T, AppError>
where
    T: Deserialize<'de> + Schema,
    D: Deserializer<'de, Error: std::fmt::Display>,
{
    let value: T = serde_path_to_error::deserialize(deserializer)
        .map_err(|err| AppError::validation(on, &[issue(err.path(), &err.inner().to_string())]))?;
    let mut issues = Vec::new();
    value.validate(&mut Path::default(), &mut issues);
    if issues.is_empty() { Ok(value) } else { Err(AppError::validation(on, &issues)) }
}

/// Converts serde's error into the shape of a constraint violation.
pub(crate) fn issue(at: &serde_path_to_error::Path, message: &str) -> Issue {
    use serde_path_to_error::Segment;
    let mut path = Path::default();
    for segment in at {
        match segment {
            Segment::Seq { index } => path.push(index),
            Segment::Map { key } => path.push(key),
            Segment::Enum { variant } => path.push(variant),
            Segment::Unknown => {}
        }
    }
    // Serde reports a missing field on its parent.
    let missing = message.strip_prefix("missing field `").and_then(|rest| rest.split('`').next());
    let mut issues = Vec::new();
    match missing {
        Some(field) => {
            path.push(field);
            path.report(&mut issues, "is required");
        }
        None => {
            // serde_json appends the position, which is noise next to a path.
            let message = message.split(" at line ").next().unwrap_or(message);
            path.report(&mut issues, message);
        }
    }
    issues.remove(0)
}

struct Pairs<'a>(&'a [Pair<'a>]);

impl<'a> Pairs<'a> {
    fn first(&self) -> Text<'a> {
        Text(self.0.first().map(|(_, value)| value.into()).into_iter().collect())
    }
}

macro_rules! forward_to_text {
    ($($method:ident)*) => {$(
        fn $method<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
            self.first().$method(visitor)
        }
    )*};
}

impl<'de> Deserializer<'de> for Pairs<'de> {
    type Error = Error;

    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        visitor.visit_map(Groups::new(self.0))
    }
    fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        if self.0.is_empty() { visitor.visit_none() } else { visitor.visit_some(self) }
    }
    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        _: &'static str,
        visitor: V,
    ) -> Result<V::Value, Error> {
        visitor.visit_newtype_struct(self)
    }
    fn deserialize_enum<V: Visitor<'de>>(
        self,
        name: &'static str,
        variants: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Error> {
        self.first().deserialize_enum(name, variants, visitor)
    }

    forward_to_text! {
        deserialize_bool deserialize_i8 deserialize_i16 deserialize_i32 deserialize_i64
        deserialize_i128 deserialize_u8 deserialize_u16 deserialize_u32 deserialize_u64
        deserialize_u128 deserialize_f32 deserialize_f64 deserialize_char deserialize_str
        deserialize_string
    }
    forward_to_deserialize_any! {
        bytes byte_buf unit unit_struct seq tuple tuple_struct map struct identifier ignored_any
    }
}

/// The pairs with repeated keys merged, in order of first appearance.
struct Groups<'a> {
    groups: std::vec::IntoIter<(&'a str, Vec<Item<'a>>)>,
    values: Vec<Item<'a>>,
}

impl<'a> Groups<'a> {
    /// Linear, as clients can send a lot of keys.
    fn new(pairs: &'a [Pair<'a>]) -> Self {
        let mut positions = HashMap::new();
        let mut groups: Vec<(&str, Vec<Item>)> = Vec::new();
        for (key, value) in pairs {
            let position = *positions.entry(&**key).or_insert_with(|| {
                groups.push((key, Vec::new()));
                groups.len() - 1
            });
            groups[position].1.push(value.into());
        }
        Self { groups: groups.into_iter(), values: Vec::new() }
    }
}

impl<'de> MapAccess<'de> for Groups<'de> {
    type Error = Error;

    fn next_key_seed<K: DeserializeSeed<'de>>(
        &mut self,
        seed: K,
    ) -> Result<Option<K::Value>, Error> {
        let Some((key, values)) = self.groups.next() else { return Ok(None) };
        self.values = values;
        seed.deserialize(Text(vec![Item::Text(key)])).map(Some)
    }

    fn next_value_seed<S: DeserializeSeed<'de>>(&mut self, seed: S) -> Result<S::Value, Error> {
        seed.deserialize(Text(std::mem::take(&mut self.values)))
    }
}

/// The values given for one key.
struct Text<'a>(Vec<Item<'a>>);

impl<'a> Text<'a> {
    /// The last value wins when a single one is wanted.
    fn single(&self) -> Result<&'a str, Error> {
        match self.0.last() {
            Some(Item::Text(text)) => Ok(text),
            Some(Item::File(_)) => Err(de::Error::custom("expected text, not a file")),
            None => Err(de::Error::custom("is required")),
        }
    }
}

macro_rules! parse {
    ($($method:ident $visit:ident $ty:ty,)*) => {$(
        fn $method<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
            let text = self.single()?;
            match text.parse::<$ty>() {
                Ok(value) => visitor.$visit(value),
                Err(_) => Err(de::Error::invalid_type(Unexpected::Str(text), &visitor)),
            }
        }
    )*};
}

impl<'de> Deserializer<'de> for Text<'de> {
    type Error = Error;

    parse! {
        deserialize_bool visit_bool bool,
        deserialize_i8 visit_i8 i8,
        deserialize_i16 visit_i16 i16,
        deserialize_i32 visit_i32 i32,
        deserialize_i64 visit_i64 i64,
        deserialize_i128 visit_i128 i128,
        deserialize_u8 visit_u8 u8,
        deserialize_u16 visit_u16 u16,
        deserialize_u32 visit_u32 u32,
        deserialize_u64 visit_u64 u64,
        deserialize_u128 visit_u128 u128,
    }

    fn deserialize_f32<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        self.deserialize_f64(visitor)
    }
    fn deserialize_f64<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        let text = self.single()?;
        match text.parse::<f64>() {
            // As in JSON, there is no NaN and no infinity.
            Ok(value) if value.is_finite() => visitor.visit_f64(value),
            _ => Err(de::Error::invalid_type(Unexpected::Str(text), &visitor)),
        }
    }

    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        visitor.visit_borrowed_str(self.single()?)
    }
    /// Unknown fields may be anything, also files.
    fn deserialize_ignored_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        visitor.visit_unit()
    }
    fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        if self.0.is_empty() { visitor.visit_none() } else { visitor.visit_some(self) }
    }
    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        name: &'static str,
        visitor: V,
    ) -> Result<V::Value, Error> {
        if name == file::TOKEN {
            let Some(Item::File(file)) = self.0.last() else {
                return Err(de::Error::custom("expected a file"));
            };
            return visitor.visit_newtype_struct(Upload(file));
        }
        visitor.visit_newtype_struct(self)
    }
    fn deserialize_seq<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        visitor.visit_seq(SeqDeserializer::new(self.0.into_iter()))
    }
    fn deserialize_enum<V: Visitor<'de>>(
        self,
        _: &'static str,
        _: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Error> {
        visitor.visit_enum(self.single()?.into_deserializer())
    }

    forward_to_deserialize_any! {
        char str string bytes byte_buf unit unit_struct tuple tuple_struct map struct
        identifier
    }
}

/// One value of a key.
#[derive(Clone, Copy)]
enum Item<'a> {
    Text(&'a str),
    File(&'a File),
}

impl<'a> From<&'a Raw<'a>> for Item<'a> {
    fn from(raw: &'a Raw<'a>) -> Self {
        match raw {
            Raw::Text(text) => Self::Text(text),
            Raw::File(file) => Self::File(file),
        }
    }
}

impl<'de> IntoDeserializer<'de, Error> for Item<'de> {
    type Deserializer = Text<'de>;
    fn into_deserializer(self) -> Text<'de> {
        Text(vec![self])
    }
}

/// Hands a file over to its `Deserialize` implementation.
struct Upload<'a>(&'a File);

impl<'de> Deserializer<'de> for Upload<'de> {
    type Error = Error;

    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        visitor.visit_seq(UploadFields { file: self.0, next: 0 })
    }
    forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string bytes byte_buf option
        unit unit_struct newtype_struct seq tuple tuple_struct map struct enum identifier
        ignored_any
    }
}

struct UploadFields<'a> {
    file: &'a File,
    next: usize,
}

impl<'de> SeqAccess<'de> for UploadFields<'de> {
    type Error = Error;

    fn next_element_seed<S: DeserializeSeed<'de>>(
        &mut self,
        seed: S,
    ) -> Result<Option<S::Value>, Error> {
        self.next += 1;
        let text = |text: &'de Option<String>| Text(text.iter().map(|t| Item::Text(t)).collect());
        match self.next {
            1 => seed.deserialize(text(&self.file.name)).map(Some),
            2 => seed.deserialize(text(&self.file.content_type)).map(Some),
            3 => seed.deserialize(Owned(self.file.data.to_vec())).map(Some),
            _ => Ok(None),
        }
    }
}

/// Owned bytes, which serde has no ready-made deserializer for.
struct Owned(Vec<u8>);

impl<'de> Deserializer<'de> for Owned {
    type Error = Error;

    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        visitor.visit_byte_buf(self.0)
    }
    forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string bytes byte_buf option
        unit unit_struct newtype_struct seq tuple tuple_struct map struct enum identifier
        ignored_any
    }
}
