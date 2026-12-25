use std::{borrow::Cow, collections::BTreeMap, collections::HashMap};

use bytes::Bytes;
use http::{HeaderValue, StatusCode, header};
use serde::Serialize;
use serde_json::Value;

use crate::{Error, Operation, ResponseBody, Schema};

/// An HTTP response.
pub type Response = http::Response<ResponseBody>;

/// Types a handler can return.
///
/// Types marked with [`#[model]`](macro@crate::model) implement it and answer
/// with JSON.
pub trait IntoResponse: Send + 'static {
    /// Builds the response.
    fn into_response(self) -> Result<Response, Error>;

    /// Documents the response for OpenAPI.
    fn describe(op: &mut Operation) {
        let _ = op;
    }
}

fn with_type(body: impl Into<ResponseBody>, content_type: &'static str) -> Response {
    let mut response = http::Response::new(body.into());
    response.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    response
}

impl IntoResponse for Response {
    fn into_response(self) -> Result<Response, Error> {
        Ok(self)
    }
}

impl IntoResponse for () {
    fn into_response(self) -> Result<Response, Error> {
        Ok(http::Response::new(ResponseBody::empty()))
    }
}

impl IntoResponse for StatusCode {
    fn into_response(self) -> Result<Response, Error> {
        let mut response =
            with_type(self.canonical_reason().unwrap_or_default(), "text/plain; charset=utf-8");
        // These must not carry a body.
        if self.is_informational() || self == Self::NO_CONTENT || self == Self::NOT_MODIFIED {
            response = http::Response::new(ResponseBody::empty());
        }
        *response.status_mut() = self;
        Ok(response)
    }
}

impl IntoResponse for Bytes {
    fn into_response(self) -> Result<Response, Error> {
        Ok(with_type(self, "application/octet-stream"))
    }
    fn describe(op: &mut Operation) {
        op.response("application/octet-stream", Value::Object(Default::default()));
    }
}

macro_rules! text {
    ($($ty:ty => $convert:expr),* $(,)?) => {$(
        impl IntoResponse for $ty {
            fn into_response(self) -> Result<Response, Error> {
                let convert: fn($ty) -> Bytes = $convert;
                Ok(with_type(convert(self), "text/plain; charset=utf-8"))
            }
            fn describe(op: &mut Operation) {
                let schema = <$ty as Schema>::schema(op.registry());
                op.response("text/plain", schema);
            }
        }
    )*};
}
text! {
    &'static str => |v| v.into(),
    String => |v| v.into(),
    Cow<'static, str> => |v| match v {
        Cow::Borrowed(v) => v.into(),
        Cow::Owned(v) => v.into(),
    },
    bool => |v| v.to_string().into(),
    u8 => |v| v.to_string().into(),
    u16 => |v| v.to_string().into(),
    u32 => |v| v.to_string().into(),
    u64 => |v| v.to_string().into(),
    usize => |v| v.to_string().into(),
    i8 => |v| v.to_string().into(),
    i16 => |v| v.to_string().into(),
    i32 => |v| v.to_string().into(),
    i64 => |v| v.to_string().into(),
    isize => |v| v.to_string().into(),
    f32 => |v| v.to_string().into(),
    f64 => |v| v.to_string().into(),
}

/// Answers with any serializable value as JSON.
#[derive(Debug, Clone)]
pub struct Json<T>(pub T);

impl<T: Serialize + Schema + Send + 'static> IntoResponse for Json<T> {
    fn into_response(self) -> Result<Response, Error> {
        Ok(with_type(serde_json::to_vec(&self.0)?, "application/json"))
    }
    fn describe(op: &mut Operation) {
        let schema = T::schema(op.registry());
        op.response("application/json", schema);
    }
}

macro_rules! json {
    ($([$($generics:tt)*] $ty:ty),* $(,)?) => {$(
        impl<$($generics)*> IntoResponse for $ty {
            fn into_response(self) -> Result<Response, Error> {
                Json(self).into_response()
            }
            fn describe(op: &mut Operation) {
                Json::<Self>::describe(op);
            }
        }
    )*};
}
json! {
    [] Value,
    [T: Serialize + Schema + Send + 'static] Vec<T>,
    [T: Serialize + Schema + Send + 'static] HashMap<String, T>,
    [T: Serialize + Schema + Send + 'static] BTreeMap<String, T>,
}

/// Answers with an HTML document.
#[derive(Debug, Clone)]
pub struct Html<T>(pub T);

impl<T: Into<Bytes> + Send + 'static> IntoResponse for Html<T> {
    fn into_response(self) -> Result<Response, Error> {
        Ok(with_type(self.0.into(), "text/html; charset=utf-8"))
    }
    fn describe(op: &mut Operation) {
        op.response("text/html", serde_json::json!({ "type": "string" }));
    }
}

/// A response with an explicit status, see [`status`].
#[derive(Debug, Clone)]
pub struct Status<T>(pub(crate) StatusCode, pub(crate) T);

/// Answers with `body` and the given status.
///
/// Return it to answer directly, or return it as `Err` to go through the
/// `on_error` hooks first.
///
/// # Panics
///
/// If `code` is not between 100 and 999.
#[track_caller]
pub fn status<T: IntoResponse>(code: u16, body: T) -> Status<T> {
    match StatusCode::from_u16(code) {
        Ok(code) => Status(code, body),
        Err(_) => panic!("{code} is not a valid status code"),
    }
}

impl<T: IntoResponse> IntoResponse for Status<T> {
    fn into_response(self) -> Result<Response, Error> {
        let mut response = self.1.into_response()?;
        *response.status_mut() = self.0;
        Ok(response)
    }
    fn describe(op: &mut Operation) {
        T::describe(op);
    }
}

/// A redirect, see [`redirect`].
#[derive(Debug, Clone)]
pub struct Redirect {
    location: String,
    status: StatusCode,
}

/// Sends the client to `location` with status 302.
pub fn redirect(location: impl Into<String>) -> Redirect {
    Redirect { location: location.into(), status: StatusCode::FOUND }
}

impl Redirect {
    /// Uses 308, which clients may cache forever.
    pub fn permanent(mut self) -> Self {
        self.status = StatusCode::PERMANENT_REDIRECT;
        self
    }
}

impl IntoResponse for Redirect {
    fn into_response(self) -> Result<Response, Error> {
        let mut response = http::Response::new(ResponseBody::empty());
        *response.status_mut() = self.status;
        let location = HeaderValue::try_from(self.location)?;
        response.headers_mut().insert(header::LOCATION, location);
        Ok(response)
    }
}

impl<T: IntoResponse, E: Into<Error> + Send + 'static> IntoResponse for Result<T, E> {
    fn into_response(self) -> Result<Response, Error> {
        self.map_err(Into::into)?.into_response()
    }
    fn describe(op: &mut Operation) {
        T::describe(op);
    }
}
