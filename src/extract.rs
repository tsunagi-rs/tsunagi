use std::{
    any::type_name,
    net::SocketAddr,
    ops::{Deref, DerefMut},
    sync::{Arc, Mutex, MutexGuard},
};

use bytes::Bytes;
use cookie::{Cookie, CookieJar, Key};
use http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, Uri, header};
use serde::de::DeserializeOwned;
use serde_json::error::Category;

use crate::{
    Context, Error, Operation, Response, Schema,
    context::Shared,
    file::Part,
    openapi::{Location, Need},
    schema::Path,
    values::{self, Raw},
};

/// Something a handler or hook can ask for as an argument.
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot be used as a handler argument",
    note = "wrap input types in `Body`, `Query`, `Params` or `Headers`, and shared values in `State`"
)]
pub trait Extract: Sized + Send + 'static {
    /// Declares what the argument needs and how it is documented.
    fn describe(op: &mut Operation) {
        let _ = op;
    }

    /// Checks the input. For route handlers this runs before the
    /// `before_handle` hooks, so those only ever see valid requests.
    fn prepare(ctx: &mut Context) -> Result<(), Error> {
        let _ = ctx;
        Ok(())
    }

    /// Produces the value.
    fn extract(ctx: &mut Context) -> Result<Self, Error>;
}

/// Input that can be described and validated.
pub(crate) trait Input: Schema + DeserializeOwned + Send + Sync + 'static {}
impl<T: Schema + DeserializeOwned + Send + Sync + 'static> Input for T {}

macro_rules! input {
    ($(#[$doc:meta])* $name:ident, $describe:expr, $read:expr) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
        pub struct $name<T>(pub T);

        impl<T> Deref for $name<T> {
            type Target = T;
            fn deref(&self) -> &T {
                &self.0
            }
        }
        impl<T> DerefMut for $name<T> {
            fn deref_mut(&mut self) -> &mut T {
                &mut self.0
            }
        }

        impl<T: Schema + DeserializeOwned + Send + Sync + 'static> Extract for $name<T> {
            fn describe(op: &mut Operation) {
                let describe: fn(&mut Operation) = $describe;
                describe(op);
            }
            fn prepare(ctx: &mut Context) -> Result<(), Error> {
                let read: fn(&Context) -> Result<T, Error> = $read;
                let value = read(ctx)?;
                // Keep the value so that `extract` does not have to parse again.
                ctx.insert(Mutex::new(Some(Self(value))));
                Ok(())
            }
            fn extract(ctx: &mut Context) -> Result<Self, Error> {
                let prepared = ctx
                    .get::<Mutex<Option<Self>>>()
                    .and_then(|slot| slot.lock().ok()?.take());
                match prepared {
                    Some(value) => Ok(value),
                    None => {
                        let read: fn(&Context) -> Result<T, Error> = $read;
                        read(ctx).map(Self)
                    }
                }
            }
        }
    };
}

input! {
    /// The request body, from JSON, a form (URL-encoded or multipart) or
    /// plain text.
    Body, |op| op.body::<T>(), read_body::<T>
}
input! {
    /// The query string. Text is converted to the types of the fields;
    /// repeated keys fill a `Vec`.
    Query,
    |op| op.parameters::<T>(Location::Query),
    |ctx| values::from_pairs("query", &ctx.query_pairs())
}
input! {
    /// The path parameters, as a struct or, for a single one, as a plain value
    /// like `Params<u64>`.
    Params,
    |op| op.parameters::<T>(Location::Path),
    |ctx| values::from_pairs("params", &ctx.param_pairs())
}
input! {
    /// The request headers as a struct. Names are matched in lowercase, so use
    /// `#[serde(rename_all = "kebab-case")]`. For all headers, take a
    /// [`HeaderMap`] instead.
    Headers,
    |op| op.parameters::<T>(Location::Header),
    |ctx| values::from_pairs("headers", &ctx.header_pairs())
}

fn read_body<T: Input>(ctx: &Context) -> Result<T, Error> {
    let body = ctx.body().ok_or_else(|| Error::parse("the body was not read"))?;
    match ctx.content_type().as_str() {
        "application/x-www-form-urlencoded" => {
            values::from_pairs("body", &values::parse_form(body))
        }
        "multipart/form-data" => match &ctx.parts {
            Some(Ok(parts)) => {
                let pairs: Vec<_> = parts
                    .iter()
                    .map(|(key, part)| {
                        let value = match part {
                            Part::Text(text) => Raw::Text(text.into()),
                            Part::File(file) => Raw::File(file),
                        };
                        (key.into(), value)
                    })
                    .collect();
                values::from_pairs("body", &pairs)
            }
            Some(Err(err)) => Err(err.clone()),
            None => Err(Error::parse("the body was not read")),
        },
        "text/plain" => {
            let text = std::str::from_utf8(body).map_err(|_| Error::parse("invalid UTF-8"))?;
            values::from_text("body", text)
        }
        json if json == "application/json" || json.ends_with("+json") => read_json("body", body),
        other => Err(Error::unsupported_media_type(other)),
    }
}

pub(crate) fn read_json<T: Schema + DeserializeOwned>(on: &str, body: &[u8]) -> Result<T, Error> {
    // Lets an optional body be left out.
    let body = if body.is_empty() { b"null" } else { body };
    let mut json = serde_json::Deserializer::from_slice(body);
    let value: T = serde_path_to_error::deserialize(&mut json).map_err(|err| {
        let message = err.inner().to_string();
        match err.inner().classify() {
            Category::Data => Error::validation(on, &[values::issue(err.path(), &message)]),
            _ => Error::parse(format!("invalid JSON: {message}")),
        }
    })?;
    json.end().map_err(|err| Error::parse(format!("invalid JSON: {err}")))?;
    let mut issues = Vec::new();
    value.validate(&mut Path::default(), &mut issues);
    if issues.is_empty() { Ok(value) } else { Err(Error::validation(on, &issues)) }
}

/// The raw body.
impl Extract for Bytes {
    fn describe(op: &mut Operation) {
        op.raw_body();
    }
    fn extract(ctx: &mut Context) -> Result<Self, Error> {
        ctx.body().cloned().ok_or_else(|| Error::parse("the body was not read"))
    }
}

/// Shared state, registered with [`Tsunagi::state`](crate::Tsunagi::state).
///
/// Every request sees the same value, so use atomics or locks to change it.
#[derive(Debug)]
pub struct State<T>(Arc<T>);

impl<T> Clone for State<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T> Deref for State<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.0
    }
}

impl<T: Send + Sync + 'static> Extract for State<T> {
    fn describe(op: &mut Operation) {
        op.need(Need::state::<T>());
    }
    fn extract(ctx: &mut Context) -> Result<Self, Error> {
        let missing = || Error::internal(format!("no state of type `{}`", type_name::<T>()));
        ctx.state().map(Self).ok_or_else(missing)
    }
}

/// A value computed for this request by [`derive`](crate::Tsunagi::derive) or
/// [`resolve`](crate::Tsunagi::resolve).
///
/// In `on_error` and `on_after_response` hooks the request may have failed
/// before the value was computed; ask for an `Option<Derived<T>>` there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Derived<T>(pub T);

impl<T> Deref for Derived<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.0
    }
}

impl<T: Clone + Send + Sync + 'static> Extract for Derived<T> {
    fn describe(op: &mut Operation) {
        op.need(Need::derived::<T>());
    }
    fn extract(ctx: &mut Context) -> Result<Self, Error> {
        let missing = || Error::internal(format!("no derived `{}`", type_name::<T>()));
        ctx.get::<Self>().cloned().ok_or_else(missing)
    }
}

impl<T: Clone + Send + Sync + 'static> Extract for Option<Derived<T>> {
    fn extract(ctx: &mut Context) -> Result<Self, Error> {
        Ok(ctx.get::<Derived<T>>().cloned())
    }
}

/// Changes the status and headers of the response, whoever produces it.
#[derive(Debug, Clone, Default)]
pub struct Set(Arc<Mutex<Changes>>);

#[derive(Debug, Default)]
struct Changes {
    status: Option<StatusCode>,
    headers: Vec<(HeaderName, HeaderValue, bool)>,
    invalid: Option<String>,
}

impl Set {
    fn lock(&self) -> MutexGuard<'_, Changes> {
        self.0.lock().unwrap_or_else(|err| err.into_inner())
    }

    /// Sets the status, unless the handler returns one itself or fails.
    ///
    /// # Panics
    ///
    /// If `code` is not between 100 and 999.
    #[track_caller]
    pub fn status(&self, code: u16) -> &Self {
        let Ok(code) = StatusCode::from_u16(code) else {
            panic!("{code} is not a valid status code");
        };
        self.lock().status = Some(code);
        self
    }

    /// Sets a header, replacing earlier values. An invalid name or value turns
    /// the response into an internal error.
    pub fn header(&self, name: impl AsRef<str>, value: impl AsRef<str>) -> &Self {
        self.put(name.as_ref(), value.as_ref(), false)
    }

    /// Adds a header, keeping earlier values. Otherwise like [`Set::header`].
    pub fn append(&self, name: impl AsRef<str>, value: impl AsRef<str>) -> &Self {
        self.put(name.as_ref(), value.as_ref(), true)
    }

    fn put(&self, name: &str, value: &str, append: bool) -> &Self {
        let mut changes = self.lock();
        match (HeaderName::try_from(name), HeaderValue::try_from(value)) {
            (Ok(name), Ok(value)) => changes.headers.push((name, value, append)),
            _ => changes.invalid = Some(format!("invalid name or value for header `{name}`")),
        }
        drop(changes);
        self
    }

    pub(crate) fn apply(&self, response: &mut Response) -> Result<(), Error> {
        let mut changes = self.lock();
        if let Some(message) = changes.invalid.take() {
            return Err(Error::internal(message));
        }
        if let Some(status) = changes.status
            && response.status() == StatusCode::OK
        {
            *response.status_mut() = status;
        }
        for (name, value, append) in changes.headers.drain(..) {
            if append {
                response.headers_mut().append(name, value);
            } else {
                response.headers_mut().insert(name, value);
            }
        }
        Ok(())
    }
}

impl Extract for Set {
    fn extract(ctx: &mut Context) -> Result<Self, Error> {
        Ok(ctx.set())
    }
}

/// Reads the cookies of the request and sets those of the response.
#[derive(Debug, Clone)]
pub struct Cookies(Arc<Mutex<CookieJar>>);

impl Cookies {
    pub(crate) fn parse<'a>(headers: impl Iterator<Item = &'a str>) -> Self {
        let mut jar = CookieJar::new();
        for header in headers {
            for cookie in Cookie::split_parse_encoded(header.to_owned()).flatten() {
                jar.add_original(cookie);
            }
        }
        Self(Arc::new(Mutex::new(jar)))
    }

    fn lock(&self) -> MutexGuard<'_, CookieJar> {
        self.0.lock().unwrap_or_else(|err| err.into_inner())
    }

    /// The value of a cookie, including changes made during this request.
    pub fn get(&self, name: &str) -> Option<String> {
        self.lock().get(name).map(|cookie| cookie.value().to_owned())
    }

    /// Sets a cookie, for the whole site unless it names a path.
    pub fn set(&self, cookie: impl Into<Cookie<'static>>) {
        let mut cookie = cookie.into();
        if cookie.path().is_none() {
            cookie.set_path("/");
        }
        self.lock().add(cookie);
    }

    /// Removes a cookie that was set for the whole site.
    pub fn remove(&self, name: impl Into<String>) {
        self.lock().remove(Cookie::build(name.into()).path("/"));
    }

    pub(crate) fn apply(&self, response: &mut Response) -> Result<(), Error> {
        for cookie in self.lock().delta() {
            let value = HeaderValue::try_from(cookie.encoded().to_string())?;
            response.headers_mut().append(header::SET_COOKIE, value);
        }
        Ok(())
    }
}

impl Extract for Cookies {
    fn extract(ctx: &mut Context) -> Result<Self, Error> {
        Ok(ctx.cookies())
    }
}

/// Cookies that clients can read but not change, as they carry a signature.
///
/// Requires [`Tsunagi::cookie_secrets`](crate::Tsunagi::cookie_secrets).
#[derive(Clone)]
pub struct SignedCookies {
    cookies: Cookies,
    shared: Arc<Shared>,
}

impl SignedCookies {
    /// The value of a cookie, if it is there and its signature is valid.
    pub fn get(&self, name: &str) -> Option<String> {
        let jar = self.cookies.lock();
        let mut secrets = self.shared.cookie_secrets.iter();
        secrets.find_map(|secret| {
            Some(jar.signed(&cookie_key(secret, name)).get(name)?.value().to_owned())
        })
    }

    /// Signs and sets a cookie. Otherwise like [`Cookies::set`].
    pub fn set(&self, cookie: impl Into<Cookie<'static>>) {
        let mut cookie = cookie.into();
        if let Some(secret) = self.shared.cookie_secrets.first() {
            let key = cookie_key(secret, cookie.name());
            self.cookies.lock().signed_mut(&key).add(cookie.clone());
            let signed = self.cookies.lock().get(cookie.name()).map(|c| c.value().to_owned());
            cookie.set_value(signed.unwrap_or_default());
            self.cookies.set(cookie);
        }
    }

    /// Removes a cookie, see [`Cookies::remove`].
    pub fn remove(&self, name: impl Into<String>) {
        self.cookies.remove(name);
    }
}

/// Every name has its own key. The signature covers only the value, so with a
/// common key clients could move a value from one cookie to another.
fn cookie_key(secret: &[u8], name: &str) -> Key {
    Key::derive_from(&[secret, b"\0", name.as_bytes()].concat())
}

impl Extract for SignedCookies {
    fn describe(op: &mut Operation) {
        op.need(Need::CookieSecret);
    }
    fn extract(ctx: &mut Context) -> Result<Self, Error> {
        Ok(Self { cookies: ctx.cookies(), shared: ctx.shared.clone() })
    }
}

/// The address of the client, `None` for requests made through
/// [`App::handle`](crate::App::handle).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RemoteAddr(pub Option<SocketAddr>);

impl Extract for RemoteAddr {
    fn extract(ctx: &mut Context) -> Result<Self, Error> {
        Ok(Self(ctx.remote_addr()))
    }
}

impl Extract for Method {
    fn extract(ctx: &mut Context) -> Result<Self, Error> {
        Ok(ctx.method().clone())
    }
}

impl Extract for Uri {
    fn extract(ctx: &mut Context) -> Result<Self, Error> {
        Ok(ctx.uri().clone())
    }
}

impl Extract for HeaderMap {
    fn extract(ctx: &mut Context) -> Result<Self, Error> {
        Ok(ctx.headers().clone())
    }
}

/// The response so far. Only for `map_response` hooks.
impl Extract for Response {
    fn describe(op: &mut Operation) {
        op.need(Need::Response);
    }
    fn extract(ctx: &mut Context) -> Result<Self, Error> {
        ctx.response.take().ok_or_else(|| Error::internal("there is no response yet"))
    }
}

/// The error being handled. Only for `on_error` hooks.
impl Extract for Error {
    fn describe(op: &mut Operation) {
        op.need(Need::Error);
    }
    fn extract(ctx: &mut Context) -> Result<Self, Error> {
        ctx.error.clone().ok_or_else(|| Error::internal("there is no error"))
    }
}
