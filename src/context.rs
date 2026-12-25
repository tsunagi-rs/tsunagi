use std::{
    any::{Any, TypeId},
    borrow::Cow,
    collections::HashMap,
    net::SocketAddr,
    sync::Arc,
};

use bytes::Bytes;
use http::{HeaderMap, Method, Uri, header, request::Parts};
use percent_encoding::percent_decode_str;

use crate::{Cookies, Error, RequestBody, Response, Set, extract, values::Pair};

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

/// Everything known about the request being handled.
///
/// Handlers do not see it; they ask for the parts they need. It is what an
/// [`Extract`](crate::Extract) implementation works with.
pub struct Context {
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    remote: Option<SocketAddr>,
    pub(crate) route: Option<Arc<str>>,
    pub(crate) params: Vec<(Arc<str>, String)>,
    pub(crate) state: Arc<TypeMap>,
    values: Vec<(TypeId, Box<dyn Any + Send + Sync>)>,
    unread: Option<RequestBody>,
    body: Option<Bytes>,
    pub(crate) set: Option<Set>,
    pub(crate) cookies: Option<Cookies>,
    pub(crate) response: Option<Response>,
    pub(crate) error: Option<Error>,
}

impl Context {
    pub(crate) fn new(parts: Parts, body: RequestBody, state: Arc<TypeMap>) -> Self {
        Self {
            method: parts.method,
            uri: parts.uri,
            headers: parts.headers,
            remote: parts.extensions.get().copied(),
            route: None,
            params: Vec::new(),
            state,
            values: Vec::new(),
            unread: Some(body),
            body: None,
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

    /// The address of the client, if the request came over the network.
    pub fn remote_addr(&self) -> Option<SocketAddr> {
        self.remote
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
        self.state.get()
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

    pub(crate) async fn read_body(&mut self, limit: usize) -> Result<(), Error> {
        if let Some(body) = self.unread.take() {
            self.body = Some(body.read(limit).await?);
        }
        Ok(())
    }

    pub(crate) fn query_pairs(&self) -> Vec<Pair<'_>> {
        form_urlencoded::parse(self.uri.query().unwrap_or_default().as_bytes()).collect()
    }

    pub(crate) fn param_pairs(&self) -> Vec<Pair<'_>> {
        let pairs = self.params.iter();
        pairs.map(|(key, value)| (Cow::Borrowed(&**key), Cow::Borrowed(&**value))).collect()
    }

    pub(crate) fn header_pairs(&self) -> Vec<Pair<'_>> {
        let pairs = self.headers.iter();
        pairs
            .filter_map(|(key, value)| Some((key.as_str().into(), value.to_str().ok()?.into())))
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
