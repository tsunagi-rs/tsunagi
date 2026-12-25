use std::{
    any::{Any, TypeId},
    borrow::Cow,
    collections::HashMap,
    net::SocketAddr,
    sync::Arc,
};

use bytes::Bytes;
use http::{HeaderMap, Method, Uri, Version, header, request::Parts};
use hyper::upgrade::OnUpgrade;
use percent_encoding::percent_decode_str;
use tokio_util::{sync::CancellationToken, task::TaskTracker};

use crate::{
    Cookies, Error, RequestBody, Response, Set, Topics, Trace, extract,
    file::{self, Part},
    socket::Slot,
    trace::Stage,
    values::{self, Pair, Raw},
};

/// Values by type.
#[derive(Default, Clone)]
pub(crate) struct TypeMap(HashMap<TypeId, Arc<dyn Any + Send + Sync>>);

impl TypeMap {
    pub(crate) fn insert<T: Send + Sync + 'static>(&mut self, value: T) {
        self.0.insert(TypeId::of::<T>(), Arc::new(value));
    }
    pub(crate) fn get<T: Send + Sync + 'static>(&self) -> Option<Arc<T>> {
        self.0.get(&TypeId::of::<T>())?.clone().downcast().ok()
    }
    pub(crate) fn contains(&self, id: TypeId) -> bool {
        self.0.contains_key(&id)
    }
    /// Adds what is missing; existing values win.
    pub(crate) fn merge(&mut self, other: Self) {
        for (id, value) in other.0 {
            self.0.entry(id).or_insert(value);
        }
    }
}

/// What all requests to an app have in common.
pub(crate) struct Shared {
    pub(crate) state: TypeMap,
    pub(crate) topics: Topics,
    /// The first one signs, all of them verify.
    pub(crate) cookie_secrets: Vec<Vec<u8>>,
    /// Whether anything asks for a [`Trace`].
    pub(crate) traced: bool,
}

/// The connection a request came in on. The server adds it to the request.
#[derive(Clone)]
pub(crate) struct Connection {
    pub(crate) remote: SocketAddr,
    pub(crate) upgrade: Option<OnUpgrade>,
    /// Asks long-lived connections to end.
    pub(crate) shutdown: CancellationToken,
    /// Running WebSockets and `on_after_response` hooks.
    pub(crate) tasks: TaskTracker,
}

/// Everything known about the request being handled.
///
/// Handlers do not see it; they ask for the parts they need. It is what an
/// [`Extract`](crate::Extract) implementation works with.
pub struct Context {
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    version: Version,
    pub(crate) connection: Option<Connection>,
    pub(crate) slot: Option<Slot>,
    pub(crate) trace: Option<Trace>,
    pub(crate) body_limit: usize,
    pub(crate) route: Option<Arc<str>>,
    pub(crate) params: Vec<(Arc<str>, String)>,
    pub(crate) shared: Arc<Shared>,
    values: Vec<(TypeId, Box<dyn Any + Send + Sync>)>,
    unread: Option<RequestBody>,
    body: Option<Bytes>,
    /// The parts of a multipart body. An error only matters to who reads them.
    pub(crate) parts: Option<Result<Vec<(String, Part)>, Error>>,
    pub(crate) set: Option<Set>,
    pub(crate) cookies: Option<Cookies>,
    pub(crate) response: Option<Response>,
    pub(crate) error: Option<Error>,
}

impl Context {
    pub(crate) fn new(mut parts: Parts, body: RequestBody, shared: Arc<Shared>) -> Self {
        Self {
            method: parts.method,
            uri: parts.uri,
            headers: parts.headers,
            version: parts.version,
            connection: parts.extensions.remove(),
            slot: None,
            trace: shared.traced.then(Trace::start),
            body_limit: 0,
            route: None,
            params: Vec::new(),
            shared,
            values: Vec::new(),
            unread: Some(body),
            body: None,
            parts: None,
            set: None,
            cookies: None,
            response: None,
            error: None,
        }
    }

    /// The request method.
    pub fn method(&self) -> &Method {
        &self.method
    }

    /// The request target.
    pub fn uri(&self) -> &Uri {
        &self.uri
    }

    /// The request headers.
    pub fn headers(&self) -> &HeaderMap {
        &self.headers
    }

    pub(crate) fn version(&self) -> Version {
        self.version
    }

    /// The address of the client, if the request came over the network.
    pub fn remote_addr(&self) -> Option<SocketAddr> {
        self.connection.as_ref().map(|connection| connection.remote)
    }

    /// The pattern of the matched route, like `/users/:id`.
    pub fn route(&self) -> Option<&str> {
        self.route.as_deref()
    }

    /// A path parameter.
    pub fn param(&self, name: &str) -> Option<&str> {
        let (_, value) = self.params.iter().find(|(key, _)| **key == *name)?;
        Some(value)
    }

    /// The raw body. Only read if an extractor of the route declared it with
    /// [`Operation::needs_body`](crate::Operation::needs_body).
    pub fn body(&self) -> Option<&Bytes> {
        self.body.as_ref()
    }

    /// Shared state registered with [`Tsunagi::state`](crate::Tsunagi::state).
    pub fn state<T: Send + Sync + 'static>(&self) -> Option<Arc<T>> {
        self.shared.state.get()
    }

    /// A value stored for this request.
    pub fn get<T: Send + Sync + 'static>(&self) -> Option<&T> {
        let (_, value) = self.values.iter().find(|(id, _)| *id == TypeId::of::<T>())?;
        value.downcast_ref()
    }

    /// Stores a value for the rest of this request, one per type.
    pub fn insert<T: Send + Sync + 'static>(&mut self, value: T) {
        self.insert_dyn(TypeId::of::<T>(), Box::new(value));
    }

    pub(crate) fn insert_dyn(&mut self, id: TypeId, value: Box<dyn Any + Send + Sync>) {
        match self.values.iter_mut().find(|(key, _)| *key == id) {
            Some(slot) => slot.1 = value,
            None => self.values.push((id, value)),
        }
    }

    /// The handle for changing the response.
    pub fn set(&mut self) -> Set {
        self.set.get_or_insert_default().clone()
    }

    /// The cookies of this request.
    pub fn cookies(&mut self) -> Cookies {
        let headers = &self.headers;
        self.cookies
            .get_or_insert_with(|| {
                let values = headers.get_all(header::COOKIE).iter();
                extract::Cookies::parse(values.filter_map(|value| value.to_str().ok()))
            })
            .clone()
    }

    pub(crate) async fn read_body(&mut self) -> Result<(), Error> {
        if let Some(body) = self.unread.take() {
            let body = body.read(self.body_limit).await?;
            if self.content_type() == "multipart/form-data" {
                let header = self.headers[header::CONTENT_TYPE].to_str().unwrap_or_default();
                self.parts = Some(file::parse(header, body.clone()).await);
            }
            self.body = Some(body);
        }
        Ok(())
    }

    /// The type of the body, without parameters. JSON if the client names none.
    pub(crate) fn content_type(&self) -> String {
        let value = self.headers.get(header::CONTENT_TYPE);
        let value = value.map_or("application/json", |v| v.to_str().unwrap_or_default());
        value.split(';').next().unwrap_or_default().trim().to_ascii_lowercase()
    }

    pub(crate) fn begin_stage(&mut self, stage: Stage) {
        if let Some(trace) = &mut self.trace {
            trace.begin(stage);
        }
    }

    pub(crate) fn query_pairs(&self) -> Vec<Pair<'_>> {
        values::parse_form(self.uri.query().unwrap_or_default().as_bytes())
    }

    pub(crate) fn param_pairs(&self) -> Vec<Pair<'_>> {
        let pairs = self.params.iter();
        pairs
            .map(|(key, value)| (Cow::Borrowed(&**key), Raw::Text(Cow::Borrowed(&**value))))
            .collect()
    }

    pub(crate) fn header_pairs(&self) -> Vec<Pair<'_>> {
        let pairs = self.headers.iter();
        pairs
            .filter_map(|(key, value)| {
                Some((key.as_str().into(), Raw::Text(value.to_str().ok()?.into())))
            })
            .collect()
    }
}

/// Decodes a captured path segment.
pub(crate) fn decode_param(raw: &str) -> Result<String, Error> {
    match percent_decode_str(raw).decode_utf8() {
        Ok(text) => Ok(text.into_owned()),
        Err(_) => Err(Error::parse("the path is not valid UTF-8")),
    }
}
