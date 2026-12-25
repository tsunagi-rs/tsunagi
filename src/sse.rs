use std::{
    borrow::Cow,
    pin::Pin,
    task::{Context, Poll, ready},
    time::Duration,
};

use bytes::Bytes;
use futures_core::Stream;
use http::{HeaderValue, header};
use serde::Serialize;
use tokio::{
    sync::mpsc,
    time::{Instant, Sleep},
};

use crate::{Error, IntoResponse, Operation, Response, ResponseBody, body::Endless};

/// How often a comment is sent to keep an idle connection open.
const KEEP_ALIVE: Duration = Duration::from_secs(15);

/// A server-sent event.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Event {
    data: String,
    event: Option<String>,
    id: Option<String>,
    retry: Option<Duration>,
}

impl Event {
    /// An event with text as its data.
    pub fn new(data: impl Into<String>) -> Self {
        Self { data: data.into(), ..Self::default() }
    }

    /// An event with `value` as JSON.
    pub fn json(value: &impl Serialize) -> Result<Self, Error> {
        Ok(Self::new(serde_json::to_string(value)?))
    }

    /// Names the kind of event. Browsers call theirs `message` by default.
    pub fn event(mut self, name: impl Into<String>) -> Self {
        self.event = Some(name.into());
        self
    }

    /// Lets the browser tell where it stopped, in the `last-event-id` header.
    pub fn id(mut self, id: impl Into<String>) -> Self {
        self.id = Some(id.into());
        self
    }

    /// How long the browser waits before it connects again.
    pub fn retry(mut self, after: Duration) -> Self {
        self.retry = Some(after);
        self
    }

    fn render(&self) -> Bytes {
        // A line break would start another field.
        let line = |text: &str| text.replace(['\r', '\n', '\0'], " ");
        let mut out = String::new();
        if let Some(event) = &self.event {
            out += &format!("event: {}\n", line(event));
        }
        if let Some(id) = &self.id {
            out += &format!("id: {}\n", line(id));
        }
        if let Some(retry) = self.retry {
            out += &format!("retry: {}\n", retry.as_millis());
        }
        for line in self.data.replace("\r\n", "\n").split(['\n', '\r']) {
            out += &format!("data: {line}\n");
        }
        out.push('\n');
        out.into()
    }
}

impl From<String> for Event {
    fn from(data: String) -> Self {
        Self::new(data)
    }
}

impl From<&str> for Event {
    fn from(data: &str) -> Self {
        Self::new(data)
    }
}

impl From<Cow<'_, str>> for Event {
    fn from(data: Cow<'_, str>) -> Self {
        Self::new(data)
    }
}

/// Sends the events of a stream started with [`sse`].
#[derive(Debug)]
pub struct Events(mpsc::Sender<Event>);

impl Events {
    /// Sends an event, waiting until the client is ready for it.
    pub async fn send(&self, event: impl Into<Event>) {
        // Fails only once the stream is gone, and then this future is as well.
        let _ = self.0.send(event.into()).await;
    }
}

/// A response made of server-sent events, see [`sse`].
pub struct Sse(Pin<Box<dyn Stream<Item = Event> + Send>>);

/// Answers with events as `run` sends them.
///
/// When the client leaves, `run` is dropped at its current `await`.
///
/// ```
/// # use std::time::Duration;
/// # use tsunagi::{Tsunagi, sse};
/// let app = Tsunagi::new().get("/clock", || {
///     sse(|events| async move {
///         for second in 0..60 {
///             events.send(second.to_string()).await;
///             tokio::time::sleep(Duration::from_secs(1)).await;
///         }
///     })
/// });
/// ```
pub fn sse<F: Future<Output = ()> + Send + 'static>(run: impl FnOnce(Events) -> F) -> Sse {
    let (sender, receiver) = mpsc::channel(16);
    Sse(Box::pin(Generated { run: Some(Box::pin(run(Events(sender)))), receiver }))
}

impl Sse {
    /// Answers with the items of a stream.
    pub fn new<S>(stream: S) -> Self
    where
        S: Stream<Item: Into<Event>> + Send + 'static,
    {
        use futures_util::StreamExt;
        Self(Box::pin(stream.map(Into::into)))
    }
}

/// Drives a function and yields what it sends.
struct Generated {
    run: Option<Pin<Box<dyn Future<Output = ()> + Send>>>,
    receiver: mpsc::Receiver<Event>,
}

impl Stream for Generated {
    type Item = Event;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Event>> {
        if let Poll::Ready(Some(event)) = self.receiver.poll_recv(cx) {
            return Poll::Ready(Some(event));
        }
        if let Some(run) = &mut self.run {
            let done = run.as_mut().poll(cx).is_ready();
            if done {
                self.run = None;
            }
            // It may have sent something just now.
            return match self.receiver.poll_recv(cx) {
                Poll::Ready(None) if !done => Poll::Pending,
                other => other,
            };
        }
        self.receiver.poll_recv(cx)
    }
}

/// Renders events, with comments in between if there are none for a while.
struct Rendered {
    events: Sse,
    keep_alive: Pin<Box<Sleep>>,
}

impl Stream for Rendered {
    type Item = Result<Bytes, std::convert::Infallible>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let chunk = match self.events.0.as_mut().poll_next(cx) {
            Poll::Ready(Some(event)) => event.render(),
            Poll::Ready(None) => return Poll::Ready(None),
            Poll::Pending => {
                ready!(self.keep_alive.as_mut().poll(cx));
                Bytes::from_static(b":\n\n")
            }
        };
        self.keep_alive.as_mut().reset(Instant::now() + KEEP_ALIVE);
        Poll::Ready(Some(Ok(chunk)))
    }
}

impl IntoResponse for Sse {
    fn into_response(self) -> Result<Response, Error> {
        let keep_alive = Box::pin(tokio::time::sleep(KEEP_ALIVE));
        let body = ResponseBody::stream(Rendered { events: self, keep_alive });
        let mut response = http::Response::new(body);
        let headers = response.headers_mut();
        headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("text/event-stream"));
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
        // Asks nginx not to collect the events first.
        headers.insert("x-accel-buffering", HeaderValue::from_static("no"));
        response.extensions_mut().insert(Endless);
        Ok(response)
    }

    fn describe(op: &mut Operation) {
        op.response("text/event-stream", serde_json::json!({ "type": "string" }));
    }
}
