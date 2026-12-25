use std::{
    convert::Infallible,
    pin::Pin,
    task::{Context, Poll},
};

use bytes::{Bytes, BytesMut};
use futures_core::Stream;
use http_body::{Body, Frame, SizeHint};
use http_body_util::{BodyExt, Full, combinators::UnsyncBoxBody};

use tokio_util::sync::{CancellationToken, WaitForCancellationFutureOwned};

use crate::Error;

type BoxError = Box<dyn std::error::Error + Send + Sync>;

/// The body of an incoming request.
pub struct RequestBody(Inner);

enum Inner {
    Bytes(Bytes),
    Stream(UnsyncBoxBody<Bytes, BoxError>),
}

impl RequestBody {
    pub(crate) fn incoming(body: hyper::body::Incoming) -> Self {
        Self(Inner::Stream(body.map_err(Into::into).boxed_unsync()))
    }

    pub(crate) async fn read(self, limit: usize) -> Result<Bytes, Error> {
        match self.0 {
            Inner::Bytes(bytes) if bytes.len() > limit => Err(Error::body_too_large()),
            Inner::Bytes(bytes) => Ok(bytes),
            Inner::Stream(stream) if stream.size_hint().lower() > limit as u64 => {
                Err(Error::body_too_large())
            }
            // `http_body_util::Limited` would do the same, but holding it across
            // an await makes the compiler lose track of the future being `Send`.
            Inner::Stream(mut stream) => {
                let mut out = BytesMut::new();
                while let Some(frame) = stream.frame().await {
                    let frame = frame
                        .map_err(|err| Error::parse(format!("could not read the body: {err}")))?;
                    let Ok(data) = frame.into_data() else { continue };
                    if out.len() + data.len() > limit {
                        return Err(Error::body_too_large());
                    }
                    out.extend_from_slice(&data);
                }
                Ok(out.freeze())
            }
        }
    }
}

macro_rules! from_bytes {
    ($($ty:ty),*) => {$(
        impl From<$ty> for RequestBody {
            fn from(value: $ty) -> Self {
                Self(Inner::Bytes(value.into()))
            }
        }
    )*};
}
from_bytes!(Bytes, String, &'static str, Vec<u8>);

impl From<()> for RequestBody {
    fn from((): ()) -> Self {
        Self(Inner::Bytes(Bytes::new()))
    }
}

/// The body of a response: either bytes or a stream.
pub struct ResponseBody {
    inner: Outgoing,
    /// Ends the body early.
    stop: Option<Pin<Box<WaitForCancellationFutureOwned>>>,
    /// Dropped together with the body, once the response is out.
    _on_drop: Option<OnDrop>,
}

enum Outgoing {
    Bytes(Full<Bytes>),
    Stream(UnsyncBoxBody<Bytes, BoxError>),
}

impl ResponseBody {
    /// A body without content.
    pub fn empty() -> Self {
        Bytes::new().into()
    }

    /// Sends the chunks of `stream` as they become available.
    pub fn stream<S, E>(stream: S) -> Self
    where
        S: Stream<Item = Result<Bytes, E>> + Send + 'static,
        E: Into<BoxError> + 'static,
    {
        Outgoing::Stream(StreamBody(Box::pin(stream)).boxed_unsync()).into()
    }

    /// Collects the whole body.
    pub async fn bytes(self) -> Result<Bytes, BoxError> {
        Ok(self.collect().await?.to_bytes())
    }

    /// Collects the whole body as UTF-8 text.
    pub async fn text(self) -> Result<String, BoxError> {
        Ok(String::from_utf8(self.bytes().await?.into())?)
    }

    /// Collects the whole body and parses it as JSON.
    pub async fn json<T: serde::de::DeserializeOwned>(self) -> Result<T, BoxError> {
        Ok(serde_json::from_slice(&self.bytes().await?)?)
    }

    pub(crate) fn until(mut self, token: CancellationToken) -> Self {
        self.stop = Some(Box::pin(token.cancelled_owned()));
        self
    }

    pub(crate) fn on_drop(mut self, f: impl FnOnce() + Send + 'static) -> Self {
        self._on_drop = Some(OnDrop(Some(Box::new(f))));
        self
    }
}

impl From<Outgoing> for ResponseBody {
    fn from(inner: Outgoing) -> Self {
        Self { inner, stop: None, _on_drop: None }
    }
}

impl<T: Into<Bytes>> From<T> for ResponseBody {
    fn from(value: T) -> Self {
        Outgoing::Bytes(Full::new(value.into())).into()
    }
}

impl Body for ResponseBody {
    type Data = Bytes;
    type Error = BoxError;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, BoxError>>> {
        if let Some(stop) = &mut self.stop
            && stop.as_mut().poll(cx).is_ready()
        {
            return Poll::Ready(None);
        }
        match &mut self.inner {
            Outgoing::Bytes(body) => {
                Pin::new(body).poll_frame(cx).map_err(|never: Infallible| match never {})
            }
            Outgoing::Stream(body) => Pin::new(body).poll_frame(cx),
        }
    }

    fn is_end_stream(&self) -> bool {
        match &self.inner {
            Outgoing::Bytes(body) => body.is_end_stream(),
            Outgoing::Stream(body) => body.is_end_stream(),
        }
    }

    fn size_hint(&self) -> SizeHint {
        match &self.inner {
            Outgoing::Bytes(body) => body.size_hint(),
            Outgoing::Stream(body) => body.size_hint(),
        }
    }
}

struct StreamBody<S>(Pin<Box<S>>);

impl<S, E> Body for StreamBody<S>
where
    S: Stream<Item = Result<Bytes, E>>,
    E: Into<BoxError>,
{
    type Data = Bytes;
    type Error = BoxError;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, BoxError>>> {
        self.0
            .as_mut()
            .poll_next(cx)
            .map(|item| item.map(|chunk| chunk.map(Frame::data).map_err(Into::into)))
    }
}

/// Marks responses that only end when the client leaves or the server stops.
#[derive(Clone, Copy)]
pub(crate) struct Endless;

struct OnDrop(Option<Box<dyn FnOnce() + Send>>);

impl Drop for OnDrop {
    fn drop(&mut self) {
        if let Some(f) = self.0.take() {
            f();
        }
    }
}
