use std::fmt;

use bytes::Bytes;
use serde::{
    Deserialize, Deserializer, Serialize, Serializer,
    de::{self, SeqAccess, Visitor},
    ser::SerializeStruct,
};
use serde_json::{Value, json};

use crate::{Error, Schema, schema::Registry};

/// An uploaded file, as a field of a [`#[model]`](macro@crate::model) read with
/// [`Body`](crate::Body) from `multipart/form-data`.
///
/// Uploads are kept in memory and limited like any other body; raise the limit
/// with [`RouteOptions::body_limit`](crate::RouteOptions::body_limit).
///
/// ```
/// # use tsunagi::{Body, File, Tsunagi, model};
/// #[model]
/// struct Upload {
///     title: String,
///     #[t(max_size = 5_000_000, content_type = "image/*")]
///     picture: File,
/// }
///
/// let app = Tsunagi::new().post_with(
///     "/pictures",
///     |upload: Body<Upload>| format!("{} has {} bytes", upload.title, upload.picture.data.len()),
///     |route| route.body_limit(6_000_000),
/// );
/// # app.build();
/// ```
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct File {
    /// The name on the client's computer. Do not use it as a path.
    pub name: Option<String>,
    /// The type of the content, as claimed by the client.
    pub content_type: Option<String>,
    /// The content.
    pub data: Bytes,
}

impl fmt::Debug for File {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("File")
            .field("name", &self.name)
            .field("content_type", &self.content_type)
            .field("size", &self.data.len())
            .finish()
    }
}

impl Schema for File {
    fn schema(_: &mut Registry) -> Value {
        json!({ "type": "string", "format": "binary" })
    }
}

/// Describes the file, without its content.
impl Serialize for File {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut out = serializer.serialize_struct("File", 3)?;
        out.serialize_field("name", &self.name)?;
        out.serialize_field("type", &self.content_type)?;
        out.serialize_field("size", &self.data.len())?;
        out.end()
    }
}

/// Tells our own deserializer that a file is wanted. Others get an error.
pub(crate) const TOKEN: &str = "$tsunagi::File";

impl<'de> Deserialize<'de> for File {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Wrapper;
        impl<'de> Visitor<'de> for Wrapper {
            type Value = File;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a file, sent as multipart/form-data")
            }
            fn visit_newtype_struct<D: Deserializer<'de>>(self, d: D) -> Result<File, D::Error> {
                d.deserialize_tuple(3, self)
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<File, A::Error> {
                let missing = || de::Error::custom("expected a file, sent as multipart/form-data");
                Ok(File {
                    name: seq.next_element()?.ok_or_else(missing)?,
                    content_type: seq.next_element()?.ok_or_else(missing)?,
                    data: seq.next_element::<Content>()?.ok_or_else(missing)?.0,
                })
            }
        }
        deserializer.deserialize_newtype_struct(TOKEN, Wrapper)
    }
}

/// Only our own deserializer hands out owned bytes.
struct Content(Bytes);

impl<'de> Deserialize<'de> for Content {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Owned;
        impl Visitor<'_> for Owned {
            type Value = Content;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a file, sent as multipart/form-data")
            }
            fn visit_byte_buf<E: de::Error>(self, bytes: Vec<u8>) -> Result<Content, E> {
                Ok(Content(bytes.into()))
            }
        }
        deserializer.deserialize_byte_buf(Owned)
    }
}

/// A part of a multipart body.
pub(crate) enum Part {
    Text(String),
    File(File),
}

/// Splits a `multipart/form-data` body.
pub(crate) async fn parse(content_type: &str, body: Bytes) -> Result<Vec<(String, Part)>, Error> {
    let malformed = |err: multer::Error| Error::parse(format!("invalid multipart body: {err}"));
    let boundary = multer::parse_boundary(content_type).map_err(malformed)?;
    let body = futures_util::stream::iter([Ok::<_, std::convert::Infallible>(body)]);
    let mut multipart = multer::Multipart::new(body, boundary);
    let mut parts = Vec::new();
    while let Some(field) = multipart.next_field().await.map_err(malformed)? {
        let Some(key) = field.name().map(ToOwned::to_owned) else { continue };
        let name = field.file_name().map(ToOwned::to_owned);
        let content_type = field.content_type().map(ToString::to_string);
        let data = field.bytes().await.map_err(malformed)?;
        let part = match name {
            // What browsers send for a file input left empty.
            Some(name) if name.is_empty() && data.is_empty() => continue,
            Some(name) => Part::File(File { name: Some(name), content_type, data }),
            None => Part::Text(
                String::from_utf8(data.into())
                    .map_err(|_| Error::parse(format!("the field `{key}` is not UTF-8")))?,
            ),
        };
        parts.push((key, part));
    }
    Ok(parts)
}
