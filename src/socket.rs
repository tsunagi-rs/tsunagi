use std::{
    collections::{HashMap, HashSet},
    marker::PhantomData,
    panic::AssertUnwindSafe,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use bytes::Bytes;
use futures_util::{FutureExt, SinkExt, StreamExt};
use http::{HeaderValue, Method, StatusCode, Version, header};
use hyper::upgrade::{OnUpgrade, Upgraded};
use hyper_util::rt::TokioIo;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;
use tokio::{
    sync::mpsc,
    time::{Instant, sleep_until, timeout, timeout_at},
};
use tokio_tungstenite::{
    WebSocketStream,
    tungstenite::{
        Error as WsError, Message,
        error::ProtocolError,
        handshake::derive_accept_key,
        protocol::{CloseFrame, Role, WebSocketConfig, frame::coding::CloseCode},
    },
};
use tokio_util::sync::CancellationToken;

use crate::{
    Context, Error, ErrorCode, Extract, Operation, Response, ResponseBody, Schema,
    context::Connection,
    extract::read_json,
    handler::{Erased, Handler, Step, kind},
    openapi::Need,
    schema::Registry,
    status,
};

/// How often an idle client is asked whether it is still there. Without an
/// answer until the next time, the connection is given up.
const PING_INTERVAL: Duration = Duration::from_secs(30);
/// How long a client may take to accept a message.
const SEND_TIMEOUT: Duration = Duration::from_secs(30);
/// How long the closing handshake may take.
const CLOSE_TIMEOUT: Duration = Duration::from_secs(5);
/// Published messages waiting for one client.
const INBOX: usize = 256;
/// How long a handler may go on once the server shuts down.
const GRACE: Duration = Duration::from_secs(5);
const GOODBYE: &str = "the server shuts down";

type Stream = WebSocketStream<TokioIo<Upgraded>>;

/// What goes over a WebSocket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Frame {
    /// A text message.
    Text(String),
    /// A binary message.
    Binary(Bytes),
}

/// Types that can be sent and received over a [`WebSocket`].
///
/// `String` and [`Bytes`] are sent as they are. Types marked with
/// [`#[model]`](macro@crate::model) are sent as JSON and validated when received.
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot be sent over a WebSocket",
    note = "mark it with `#[tsunagi::model]`"
)]
pub trait SocketMessage: Send + Sized + 'static {
    /// Reads a received message.
    fn decode(frame: Frame) -> Result<Self, Error>;
    /// Prepares the message for sending.
    fn encode(&self) -> Result<Frame, Error>;
    /// The schema for the documentation.
    fn schema(registry: &mut Registry) -> Value;
}

impl SocketMessage for String {
    fn decode(frame: Frame) -> Result<Self, Error> {
        match frame {
            Frame::Text(text) => Ok(text),
            Frame::Binary(_) => Err(Error::parse("expected a text message")),
        }
    }
    fn encode(&self) -> Result<Frame, Error> {
        Ok(Frame::Text(self.clone()))
    }
    fn schema(registry: &mut Registry) -> Value {
        <Self as Schema>::schema(registry)
    }
}

impl SocketMessage for Bytes {
    fn decode(frame: Frame) -> Result<Self, Error> {
        match frame {
            Frame::Text(text) => Ok(text.into()),
            Frame::Binary(bytes) => Ok(bytes),
        }
    }
    fn encode(&self) -> Result<Frame, Error> {
        Ok(Frame::Binary(self.clone()))
    }
    fn schema(_: &mut Registry) -> Value {
        serde_json::json!({ "type": "string", "format": "binary" })
    }
}

/// Marks types that go over a socket as JSON.
#[doc(hidden)]
pub trait Model {}
impl Model for Value {}

impl<T: Model + Serialize + DeserializeOwned + Schema + Send> SocketMessage for T {
    fn decode(frame: Frame) -> Result<Self, Error> {
        match frame {
            Frame::Text(text) => read_json("message", text.as_bytes()),
            Frame::Binary(bytes) => read_json("message", &bytes),
        }
    }
    fn encode(&self) -> Result<Frame, Error> {
        Ok(Frame::Text(serde_json::to_string(self)?))
    }
    fn schema(registry: &mut Registry) -> Value {
        <Self as Schema>::schema(registry)
    }
}

impl From<Frame> for Message {
    fn from(frame: Frame) -> Self {
        match frame {
            Frame::Text(text) => Self::text(text),
            Frame::Binary(bytes) => Self::binary(bytes),
        }
    }
}

/// The clients subscribed to each topic.
type Subscribers = HashMap<String, HashMap<u64, mpsc::Sender<Message>>>;

/// Sends messages to all WebSockets that subscribed to a topic.
///
/// Take it as an argument to publish from anywhere, for example after a `POST`.
/// It reaches the clients of this process only.
#[derive(Debug, Clone, Default)]
pub struct Topics(Arc<Mutex<Subscribers>>);

impl Topics {
    fn lock(&self) -> MutexGuard<'_, Subscribers> {
        self.0.lock().unwrap_or_else(|err| err.into_inner())
    }

    /// Sends `message` to all subscribers of `topic` and returns their number.
    ///
    /// A client that is too slow to keep up misses messages.
    pub fn publish<T: SocketMessage>(&self, topic: &str, message: &T) -> Result<usize, Error> {
        self.publish_except(None, topic, message)
    }

    fn publish_except<T: SocketMessage>(
        &self,
        sender: Option<u64>,
        topic: &str,
        message: &T,
    ) -> Result<usize, Error> {
        let message = Message::from(message.encode()?);
        let subscribers = self.lock();
        let others = subscribers.get(topic).into_iter().flatten();
        let mut reached = 0;
        for (_, inbox) in others.filter(|(id, _)| Some(**id) != sender) {
            match inbox.try_send(message.clone()) {
                Ok(()) => reached += 1,
                Err(_) => tracing::warn!(topic, "a client is too slow and misses a message"),
            }
        }
        Ok(reached)
    }

    fn unsubscribe(&self, id: u64, topic: &str) {
        let mut subscribers = self.lock();
        if let Some(ids) = subscribers.get_mut(topic) {
            ids.remove(&id);
            if ids.is_empty() {
                subscribers.remove(topic);
            }
        }
    }
}

impl Extract for Topics {
    fn extract(ctx: &mut Context) -> Result<Self, Error> {
        Ok(ctx.shared.topics.clone())
    }
}

/// The message being sent. Kept here so that it is not lost if `recv` or `send`
/// is cancelled halfway.
#[derive(Default)]
struct Outgoing {
    message: Option<Message>,
    /// When the client must have accepted it. Unset if all is sent.
    deadline: Option<Instant>,
}

impl Outgoing {
    fn put(&mut self, message: Message) {
        self.message = Some(message);
        self.deadline = Some(Instant::now() + SEND_TIMEOUT);
    }

    async fn deliver(&mut self, stream: &mut Stream) -> Result<(), WsError> {
        if self.message.is_some() {
            std::future::poll_fn(|cx| stream.poll_ready_unpin(cx)).await?;
            if let Some(message) = self.message.take() {
                stream.start_send_unpin(message)?;
            }
        }
        stream.flush().await?;
        self.deadline = None;
        Ok(())
    }
}

enum Link {
    /// The response with the upgrade is not sent yet.
    Waiting(OnUpgrade),
    Open(Box<Stream>),
    Closed,
}

/// Where a dropped [`WebSocket`] leaves its connection to be closed properly.
#[derive(Clone, Default)]
pub(crate) struct Slot(Arc<Mutex<Option<Box<Stream>>>>);

/// A WebSocket connection receiving `I` and sending `O`, for handlers added with
/// [`Tsunagi::ws`](crate::Tsunagi::ws).
///
/// The connection is closed when the handler returns. If it returns an error,
/// the client gets a matching close code.
pub struct WebSocket<I = String, O = I> {
    id: u64,
    link: Link,
    slot: Slot,
    topics: Topics,
    subscribed: HashSet<String>,
    inbox: mpsc::Receiver<Message>,
    outbox: mpsc::Sender<Message>,
    shutdown: CancellationToken,
    max_size: usize,
    outgoing: Outgoing,
    next_ping: Instant,
    alive: bool,
    types: PhantomData<fn(I) -> O>,
}

impl<I: SocketMessage, O: SocketMessage> WebSocket<I, O> {
    /// Waits for the next message. `None` means that the connection is closed.
    ///
    /// Published messages are passed on to the client while this waits, so call
    /// it again soon. It can be used in `tokio::select!` without losing received
    /// messages.
    ///
    /// # Errors
    ///
    /// If the message does not fit the type `I`. The connection stays open, so
    /// this may be handled or passed on with `?`.
    pub async fn recv(&mut self) -> Result<Option<I>, Error> {
        enum Event {
            Shutdown,
            Received(Option<Result<Message, WsError>>),
            Published(Message),
            Ping,
        }
        loop {
            if self.deliver().await.is_err() {
                return Ok(None);
            }
            let Ok(stream) = open(&mut self.link, self.max_size).await else { return Ok(None) };
            let event = tokio::select! {
                biased;
                () = self.shutdown.cancelled() => Event::Shutdown,
                message = stream.next() => Event::Received(message),
                Some(message) = self.inbox.recv() => Event::Published(message),
                () = sleep_until(self.next_ping) => Event::Ping,
            };
            match event {
                Event::Shutdown => {
                    self.close(CloseCode::Away.into(), GOODBYE).await;
                    return Ok(None);
                }
                Event::Received(message) => {
                    self.alive = true;
                    self.next_ping = Instant::now() + PING_INTERVAL;
                    let frame = match message {
                        Some(Ok(Message::Text(text))) => Frame::Text(text.as_str().to_owned()),
                        Some(Ok(Message::Binary(bytes))) => Frame::Binary(bytes),
                        Some(Ok(Message::Close(_))) => {
                            // Sends the answer.
                            let _ = timeout(CLOSE_TIMEOUT, stream.flush()).await;
                            self.link = Link::Closed;
                            return Ok(None);
                        }
                        Some(Ok(_)) => continue,
                        Some(Err(WsError::Capacity(err))) => {
                            self.close(CloseCode::Size.into(), &err.to_string()).await;
                            return Ok(None);
                        }
                        Some(Err(WsError::Utf8(err))) => {
                            self.close(CloseCode::Invalid.into(), &err).await;
                            return Ok(None);
                        }
                        Some(Err(WsError::Protocol(err)))
                            if err != ProtocolError::ResetWithoutClosingHandshake =>
                        {
                            self.close(CloseCode::Protocol.into(), &err.to_string()).await;
                            return Ok(None);
                        }
                        Some(Err(_)) | None => {
                            self.link = Link::Closed;
                            return Ok(None);
                        }
                    };
                    return I::decode(frame).map(Some);
                }
                Event::Published(message) => {
                    // Sent at the start of the next round.
                    self.outgoing.put(message);
                }
                Event::Ping => {
                    self.next_ping = Instant::now() + PING_INTERVAL;
                    let answered = std::mem::replace(&mut self.alive, false);
                    if !answered {
                        self.link = Link::Closed;
                        return Ok(None);
                    }
                    self.outgoing.put(Message::Ping(Bytes::new()));
                }
            }
        }
    }

    /// Sends a message to this client.
    ///
    /// # Errors
    ///
    /// If the connection is closed or the client does not accept the message.
    pub async fn send(&mut self, message: O) -> Result<(), Error> {
        let message = message.encode()?.into();
        // Something may be left of a cancelled call.
        self.deliver().await?;
        self.outgoing.put(message);
        self.deliver().await
    }

    /// Finishes sending.
    async fn deliver(&mut self) -> Result<(), Error> {
        let stream = open(&mut self.link, self.max_size).await?;
        let shutdown = tokio::select! {
            biased;
            () = self.shutdown.cancelled() => true,
            result = async {
                match self.outgoing.deadline {
                    None => Ok(Ok(())),
                    Some(at) => timeout_at(at, self.outgoing.deliver(stream)).await,
                }
            } => match result {
                Ok(Ok(())) => return Ok(()),
                Ok(Err(err)) => {
                    self.link = Link::Closed;
                    return Err(Error::disconnected(err.to_string()));
                }
                Err(_) => false,
            },
        };
        if shutdown {
            self.close(CloseCode::Away.into(), GOODBYE).await;
            return Err(Error::disconnected(GOODBYE));
        }
        self.link = Link::Closed;
        Err(Error::disconnected("the client does not read its messages"))
    }

    /// Receives what is published to `topic` from now on.
    pub fn subscribe(&mut self, topic: impl Into<String>) {
        let topic = topic.into();
        self.topics.lock().entry(topic.clone()).or_default().insert(self.id, self.outbox.clone());
        self.subscribed.insert(topic);
    }

    /// No longer receives what is published to `topic`.
    pub fn unsubscribe(&mut self, topic: &str) {
        self.topics.unsubscribe(self.id, topic);
        self.subscribed.remove(topic);
    }

    /// Sends `message` to all other subscribers of `topic`, whether this client
    /// is one or not, and returns their number.
    pub fn publish(&self, topic: &str, message: &O) -> Result<usize, Error> {
        self.topics.publish_except(Some(self.id), topic, message)
    }

    /// Closes the connection with a code such as 1000 for a normal end, or
    /// 4000 to 4999 for your own.
    pub async fn close(&mut self, code: u16, reason: &str) {
        if let Link::Open(mut stream) = std::mem::replace(&mut self.link, Link::Closed) {
            finish(&mut stream, code.into(), reason).await;
        }
    }
}

impl<I, O> Drop for WebSocket<I, O> {
    fn drop(&mut self) {
        for topic in &self.subscribed {
            self.topics.unsubscribe(self.id, topic);
        }
        if let Link::Open(stream) = std::mem::replace(&mut self.link, Link::Closed) {
            *self.slot.0.lock().unwrap_or_else(|err| err.into_inner()) = Some(stream);
        }
    }
}

/// The open connection, once the client has got the response.
async fn open(link: &mut Link, max_size: usize) -> Result<&mut Stream, Error> {
    if let Link::Waiting(upgrade) = link {
        *link = match upgrade.await {
            Ok(io) => {
                let config = WebSocketConfig::default()
                    .max_message_size(Some(max_size))
                    .max_frame_size(Some(max_size));
                let io = TokioIo::new(io);
                let stream = WebSocketStream::from_raw_socket(io, Role::Server, Some(config));
                Link::Open(Box::new(stream.await))
            }
            Err(_) => Link::Closed,
        };
    }
    match link {
        Link::Open(stream) => Ok(stream),
        _ => Err(Error::disconnected("the connection is closed")),
    }
}

/// Does the closing handshake.
async fn finish(stream: &mut Stream, code: CloseCode, reason: &str) {
    // The protocol allows 123 bytes.
    let end = (0..=reason.len().min(123)).rev().find(|i| reason.is_char_boundary(*i));
    let reason = reason[..end.unwrap_or(0)].into();
    let code = if code.is_allowed() { code } else { CloseCode::Error };
    let handshake = async {
        if stream.close(Some(CloseFrame { code, reason })).await.is_ok() {
            while let Some(Ok(_)) = stream.next().await {}
        }
    };
    let _ = timeout(CLOSE_TIMEOUT, handshake).await;
}

/// Checks for a WebSocket request and returns the key for the answer.
fn accept_key(ctx: &Context) -> Option<String> {
    let headers = ctx.headers();
    let has = |name, expected: &str| {
        let values = headers.get_all(name).iter().filter_map(|value| value.to_str().ok());
        values.flat_map(|value| value.split(',')).any(|v| v.trim().eq_ignore_ascii_case(expected))
    };
    // 16 bytes in Base64.
    let is_key = |key: &[u8]| {
        key.len() == 24
            && key.ends_with(b"==")
            && key[..22].iter().all(|b| b.is_ascii_alphanumeric() || b"+/".contains(b))
    };
    let valid = ctx.method() == Method::GET
        && ctx.version() == Version::HTTP_11
        && has(header::CONNECTION, "upgrade")
        && has(header::UPGRADE, "websocket")
        && has(header::SEC_WEBSOCKET_VERSION, "13");
    let key = headers.get(header::SEC_WEBSOCKET_KEY).filter(|_| valid)?.as_bytes();
    is_key(key).then(|| derive_accept_key(key))
}

fn upgrade_required() -> Error {
    let mut response = http::Response::new(ResponseBody::from("expected a WebSocket request"));
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("text/plain; charset=utf-8"));
    headers.insert(header::CONNECTION, HeaderValue::from_static("upgrade"));
    headers.insert(header::UPGRADE, HeaderValue::from_static("websocket"));
    headers.insert(header::SEC_WEBSOCKET_VERSION, HeaderValue::from_static("13"));
    status(StatusCode::UPGRADE_REQUIRED.as_u16(), response).into()
}

impl<I: SocketMessage, O: SocketMessage> Extract for WebSocket<I, O> {
    fn describe(op: &mut Operation) {
        op.need(Need::Socket);
        let receive = I::schema(op.registry());
        let send = O::schema(op.registry());
        op.socket(receive, send);
    }

    fn prepare(ctx: &mut Context) -> Result<(), Error> {
        let upgradable = ctx.connection.as_ref().is_some_and(|c| c.upgrade.is_some());
        let valid = upgradable && accept_key(ctx).is_some();
        if valid { Ok(()) } else { Err(upgrade_required()) }
    }

    fn extract(ctx: &mut Context) -> Result<Self, Error> {
        static NEXT_ID: AtomicU64 = AtomicU64::new(0);
        let Some(Connection { upgrade: Some(upgrade), shutdown, .. }) = &mut ctx.connection else {
            return Err(upgrade_required());
        };
        let (outbox, inbox) = mpsc::channel(INBOX);
        Ok(Self {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            link: Link::Waiting(upgrade.clone()),
            slot: ctx.slot.clone().unwrap_or_default(),
            topics: ctx.shared.topics.clone(),
            subscribed: HashSet::new(),
            inbox,
            outbox,
            shutdown: shutdown.clone(),
            max_size: ctx.body_limit,
            outgoing: Outgoing::default(),
            next_ping: Instant::now() + PING_INTERVAL,
            alive: true,
            types: PhantomData,
        })
    }
}

/// Turns a WebSocket handler into a route handler that answers with the upgrade
/// and lets the handler run in the background.
pub(crate) fn upgrade<M, H: Handler<kind::Socket, M, Value = ()>>(handler: H) -> Erased<Response> {
    Erased {
        captures: size_of::<H>() > 0,
        prepare: H::prepare,
        describe: H::describe,
        call: Arc::new(move |ctx| {
            let accept = accept_key(ctx).ok_or_else(upgrade_required)?;
            let slot = Slot::default();
            ctx.slot = Some(slot.clone());
            let step = handler.call(ctx)?;
            let path = ctx.uri().path().to_owned();
            let (tasks, shutdown) = match &ctx.connection {
                Some(connection) => (connection.tasks.clone(), connection.shutdown.clone()),
                None => return Err(upgrade_required()),
            };
            tasks.spawn(async move {
                let run = async {
                    match step {
                        Step::Ready(result) => result,
                        Step::Pending(future) => future.await,
                    }
                };
                let overdue = async {
                    shutdown.cancelled().await;
                    tokio::time::sleep(GRACE).await;
                };
                let run = AssertUnwindSafe(run).catch_unwind();
                // Dropping the handler puts the connection into the slot.
                let result = tokio::select! {
                    result = run => result
                        .unwrap_or_else(|_| Err(Error::internal("the handler panicked"))),
                    () = overdue => Err(Error::disconnected(GOODBYE)),
                };
                let (code, reason) = match &result {
                    Ok(()) => (CloseCode::Normal, ""),
                    Err(err) => match err.code() {
                        ErrorCode::Disconnected => (CloseCode::Away, err.message()),
                        ErrorCode::Internal => {
                            tracing::error!(path, "a WebSocket handler failed: {err}");
                            (CloseCode::Error, "INTERNAL_SERVER_ERROR")
                        }
                        ErrorCode::Parse | ErrorCode::Validation => {
                            (CloseCode::Invalid, err.message())
                        }
                        _ => (CloseCode::Policy, err.message()),
                    },
                };
                let stream = slot.0.lock().unwrap_or_else(|err| err.into_inner()).take();
                if let Some(mut stream) = stream {
                    finish(&mut stream, code, reason).await;
                }
            });
            let mut response = http::Response::new(ResponseBody::empty());
            *response.status_mut() = StatusCode::SWITCHING_PROTOCOLS;
            let headers = response.headers_mut();
            headers.insert(header::CONNECTION, HeaderValue::from_static("upgrade"));
            headers.insert(header::UPGRADE, HeaderValue::from_static("websocket"));
            headers.insert(header::SEC_WEBSOCKET_ACCEPT, HeaderValue::try_from(accept)?);
            Ok(Step::Ready(Ok(response)))
        }),
    }
}
