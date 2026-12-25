//! WebSockets and server-sent events, over the network.

use std::{net::SocketAddr, time::Duration};

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::oneshot,
    task::JoinHandle,
    time::timeout,
};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async,
    tungstenite::{Message, client::IntoClientRequest},
};
use tsunagi::{
    App, Body, Cors, Error, Event, OpenApi, Params, Query, Request, Set, Topics, Tsunagi,
    WebSocket, model, sse, status,
};

struct Server {
    addr: SocketAddr,
    stop: oneshot::Sender<()>,
    task: JoinHandle<std::io::Result<()>>,
}

async fn start(app: App) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (stop, stopped) = oneshot::channel();
    let task = tokio::spawn(app.serve(listener, async move {
        let _ = stopped.await;
    }));
    Server { addr, stop, task }
}

type Client = WebSocketStream<MaybeTlsStream<TcpStream>>;

impl Server {
    async fn connect(&self, path: &str) -> Client {
        connect_async(format!("ws://{}{path}", self.addr)).await.unwrap().0
    }
}

async fn next(client: &mut Client) -> Message {
    timeout(Duration::from_secs(5), client.next()).await.unwrap().unwrap().unwrap()
}

async fn text(client: &mut Client) -> String {
    next(client).await.into_text().unwrap().to_string()
}

async fn close_code(client: &mut Client) -> u16 {
    match next(client).await {
        Message::Close(Some(frame)) => frame.code.into(),
        other => panic!("expected a close frame, got {other:?}"),
    }
}

#[model]
struct Say {
    #[t(max_length = 5)]
    text: String,
}

#[model]
struct Said {
    room: String,
    text: String,
}

fn chat() -> Tsunagi {
    Tsunagi::new()
        .ws("/chat/:room", |mut ws: WebSocket<Say, Said>, room: Params<String>| async move {
            ws.subscribe(&*room);
            ws.send(Said { room: room.0.clone(), text: "welcome".into() }).await?;
            while let Some(say) = ws.recv().await? {
                if say.text == "bye" {
                    break;
                }
                ws.publish(&room, &Said { room: room.0.clone(), text: say.text })?;
            }
            Ok::<_, Error>(())
        })
        .post("/chat/:room", |room: Params<String>, text: Body<String>, topics: Topics| {
            topics
                .publish(&room, &Said { room: room.0.clone(), text: text.0 })
                .map(|n| n.to_string())
        })
}

#[tokio::test]
async fn publish_and_subscribe() {
    let app = chat().build();
    let server = start(app.clone()).await;
    let mut a = server.connect("/chat/x").await;
    let mut b = server.connect("/chat/x").await;
    let mut c = server.connect("/chat/other").await;
    for client in [&mut a, &mut b, &mut c] {
        assert!(text(client).await.contains("welcome"));
    }

    a.send(Message::text(r#"{"text":"hi"}"#)).await.unwrap();
    assert_eq!(text(&mut b).await, r#"{"room":"x","text":"hi"}"#);

    // The sender is left out above, but not here.
    let publish = async || {
        let request = Request::post("/chat/x").header("content-type", "text/plain");
        let response = app.handle(request.body("news").unwrap()).await;
        response.into_body().text().await.unwrap()
    };
    assert_eq!(publish().await, "2");
    assert!(text(&mut a).await.contains("news"));
    assert!(text(&mut b).await.contains("news"));

    // Returning closes the connection and ends the subscription.
    b.send(Message::text(r#"{"text":"bye"}"#)).await.unwrap();
    assert_eq!(close_code(&mut b).await, 1000);
    assert_eq!(publish().await, "1");

    // An invalid message ends it with an error.
    a.send(Message::text(r#"{"text":"too long"}"#)).await.unwrap();
    assert!(text(&mut a).await.contains("news"));
    assert_eq!(close_code(&mut a).await, 1007);
    assert!(timeout(Duration::from_millis(50), c.next()).await.is_err());

    // Shutting down does not wait for clients to leave.
    server.stop.send(()).unwrap();
    assert_eq!(close_code(&mut c).await, 1001);
    drop((a, b, c));
    timeout(Duration::from_secs(5), server.task).await.unwrap().unwrap().unwrap();
}

#[tokio::test]
async fn socket_limits_and_hooks() {
    let app = Tsunagi::new()
        .plugin(Cors::origins(["https://a.example"]))
        .on_after_handle(|set: Set| {
            set.header("x-hook", "1");
        })
        .ws_with(
            "/echo",
            |mut ws: WebSocket, query: Query<Value>| async move {
                ws.send(query.0.to_string()).await?;
                while let Ok(message) = ws.recv().await {
                    let Some(message) = message else { break };
                    ws.send(message).await?;
                }
                Ok::<_, Error>(())
            },
            |route| {
                route.body_limit(10).before_handle(|query: Query<Value>| {
                    query["no"].is_string().then(|| status(403, "no"))
                })
            },
        )
        .build();

    assert_eq!(app.handle(Request::get("/echo").body("").unwrap()).await.status(), 426);

    let server = start(app).await;
    let url = format!("ws://{}/echo", server.addr);
    let (mut client, response) = connect_async(format!("{url}?a=1")).await.unwrap();
    assert_eq!(response.headers()["x-hook"], "1");
    assert_eq!(text(&mut client).await, r#"{"a":"1"}"#);
    client.send(Message::Ping("p".into())).await.unwrap();
    assert_eq!(next(&mut client).await, Message::Pong("p".into()));
    client.send(Message::text("ok")).await.unwrap();
    assert_eq!(text(&mut client).await, "ok");
    client.send(Message::text("more than ten")).await.unwrap();
    assert_eq!(close_code(&mut client).await, 1009);

    let refused = async |url: &str, origin: Option<&'static str>| {
        let mut request = url.into_client_request().unwrap();
        if let Some(origin) = origin {
            request.headers_mut().insert("origin", origin.parse().unwrap());
        }
        match connect_async(request).await {
            Ok(_) => None,
            Err(tokio_tungstenite::tungstenite::Error::Http(r)) => Some(r.status().as_u16()),
            Err(err) => panic!("{err}"),
        }
    };
    assert_eq!(refused(&format!("{url}?no=1"), None).await, Some(403));
    assert_eq!(refused(&url, Some("https://evil.example")).await, Some(403));
    assert_eq!(refused(&url, Some("https://a.example")).await, None);
}

#[tokio::test]
async fn socket_mistakes() {
    let app = Tsunagi::new()
        .get("/a", |_: WebSocket| "")
        .ws("/b", || async {})
        .on_before_handle(|_: WebSocket| ())
        .get("/c", || "");
    let message = app.try_build().err().unwrap().to_string();
    assert_eq!(message.lines().count(), 4, "{message}");

    let app = chat().plugin(OpenApi::new("Chat", "1")).build();
    let response = app.handle(Request::get("/openapi/json").body("").unwrap()).await;
    let document: Value = response.into_body().json().await.unwrap();
    let socket = &document["paths"]["/chat/{room}"]["get"]["x-websocket"];
    assert_eq!(socket["receive"], json!({ "$ref": "#/components/schemas/Say" }));
}

#[tokio::test]
async fn events() {
    let app = Tsunagi::new()
        .get("/", || {
            sse(|events| async move {
                events.send("one\ntwo").await;
                tokio::task::yield_now().await;
                let event = Event::json(&json!({ "a": 1 })).unwrap();
                events.send(event.event("up\ndate").id("7").retry(Duration::from_secs(2))).await;
            })
        })
        .build();
    let response = app.handle(Request::get("/").body("").unwrap()).await;
    assert_eq!(response.headers()["content-type"], "text/event-stream");
    assert_eq!(
        response.into_body().text().await.unwrap(),
        "data: one\ndata: two\n\nevent: up date\nid: 7\nretry: 2000\ndata: {\"a\":1}\n\n"
    );
}

#[tokio::test]
async fn endless_events() {
    struct Gone(Option<oneshot::Sender<()>>);
    impl Drop for Gone {
        fn drop(&mut self) {
            let _ = self.0.take().unwrap().send(());
        }
    }
    let (gone, left) = oneshot::channel();
    let gone = std::sync::Mutex::new(Some(gone));
    let app = Tsunagi::new()
        .get("/", move || {
            let guard = gone.lock().unwrap().take().map(|gone| Gone(Some(gone)));
            sse(|events| async move {
                let _guard = guard;
                loop {
                    events.send("tick").await;
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            })
        })
        .build();
    let server = start(app).await;
    let open = async || {
        let mut stream = TcpStream::connect(server.addr).await.unwrap();
        stream.write_all(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n").await.unwrap();
        let mut buffer = [0; 1024];
        while !String::from_utf8_lossy(&buffer).contains("data: tick") {
            assert!(stream.read(&mut buffer).await.unwrap() > 0);
        }
        stream
    };
    // The function is dropped when the client leaves.
    drop(open().await);
    timeout(Duration::from_secs(5), left).await.unwrap().unwrap();
    // And open streams do not hold up the shutdown.
    let mut stream = open().await;
    server.stop.send(()).unwrap();
    timeout(Duration::from_secs(5), server.task).await.unwrap().unwrap().unwrap();
    let mut rest = String::new();
    stream.read_to_string(&mut rest).await.unwrap();
    assert!(rest.ends_with("0\r\n\r\n"), "{rest:?}");
}

#[tokio::test]
async fn cancelled_recv_loses_nothing() {
    const COUNT: usize = 60;
    let app = Tsunagi::new()
        .ws("/", |mut ws: WebSocket| async move {
            ws.subscribe("news");
            ws.send("ready".into()).await?;
            loop {
                tokio::select! {
                    message = ws.recv() => if message?.is_none() { break },
                    () = tokio::time::sleep(Duration::from_millis(2)) => {}
                }
            }
            Ok::<_, Error>(())
        })
        .get("/publish", |topics: Topics| {
            for n in 0..COUNT {
                topics.publish("news", &format!("{n}{}", " ".repeat(300_000)))?;
            }
            Ok::<_, Error>(())
        })
        .build();
    let server = start(app.clone()).await;
    let mut client = server.connect("/").await;
    assert_eq!(text(&mut client).await, "ready");
    assert_eq!(app.handle(Request::get("/publish").body("").unwrap()).await.status(), 200);
    tokio::time::sleep(Duration::from_millis(200)).await;
    for n in 0..COUNT {
        assert_eq!(text(&mut client).await.trim_end(), n.to_string());
    }
}

#[tokio::test]
async fn busy_sockets_and_shutdown() {
    let app = Tsunagi::new()
        .ws("/send", |mut ws: WebSocket| async move {
            loop {
                ws.send("tick".into()).await?;
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            #[allow(unreachable_code)]
            Ok::<_, Error>(())
        })
        .ws("/panic", |mut ws: WebSocket| async move {
            ws.recv().await.unwrap();
            panic!("on purpose");
            #[allow(unreachable_code)]
            ()
        })
        .ws("/idle", |mut ws: WebSocket| async move { while let Ok(Some(_)) = ws.recv().await {} })
        .build();
    let (first, second) = (start(app.clone()).await, start(app).await);
    let mut other = first.connect("/idle").await;

    let mut client = second.connect("/send").await;
    assert_eq!(text(&mut client).await, "tick");
    let mut panics = second.connect("/panic").await;
    panics.send(Message::text("x")).await.unwrap();
    assert_eq!(close_code(&mut panics).await, 1011);
    // Otherwise the server waits a while for the answer to its close frame.
    drop(panics);

    // Neither a handler that only sends nor the other server delays this.
    second.stop.send(()).unwrap();
    while let Some(Ok(message)) = client.next().await {
        if let Message::Close(frame) = message {
            assert_eq!(u16::from(frame.unwrap().code), 1001);
        }
    }
    timeout(Duration::from_secs(4), second.task).await.unwrap().unwrap().unwrap();
    other.send(Message::Ping("p".into())).await.unwrap();
    assert_eq!(next(&mut other).await, Message::Pong("p".into()));
}

#[tokio::test]
async fn bad_clients() {
    let app = Tsunagi::new()
        .ws("/", |mut ws: WebSocket| async move { while let Ok(Some(_)) = ws.recv().await {} })
        .build();
    let server = start(app).await;
    let open = async |line: &str, key: &str, frame: &[u8]| {
        let mut stream = TcpStream::connect(server.addr).await.unwrap();
        let head = format!(
            "{line}\r\nHost: x\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n\
             Sec-WebSocket-Version: 13\r\nSec-WebSocket-Key: {key}\r\n\r\n"
        );
        stream.write_all(head.as_bytes()).await.unwrap();
        let mut buffer = vec![0; 1024];
        let n = stream.read(&mut buffer).await.unwrap();
        let head = String::from_utf8_lossy(&buffer[..n]).to_lowercase();
        if frame.is_empty() {
            return (head, 0);
        }
        stream.write_all(frame).await.unwrap();
        let n = timeout(Duration::from_secs(2), stream.read(&mut buffer)).await.unwrap().unwrap();
        assert!(n >= 4 && buffer[0] == 0x88, "{:?}", &buffer[..n]);
        (head, u16::from_be_bytes([buffer[2], buffer[3]]))
    };
    let (get, key) = ("GET / HTTP/1.1", "dGhlIHNhbXBsZSBub25jZQ==");
    let (head, _) = open(get, "x", b"").await;
    assert!(head.contains(" 426 ") && head.contains("sec-websocket-version: 13"), "{head}");
    assert!(open("HEAD / HTTP/1.1", key, b"").await.0.contains(" 426 "));
    assert!(open("GET / HTTP/1.0", key, b"").await.0.contains(" 426 "));
    // Invalid UTF-8, then a frame without a mask.
    assert_eq!(open(get, key, &[0x81, 0x81, 0, 0, 0, 0, 0xff]).await.1, 1007);
    assert_eq!(open(get, key, &[0x81, 0x01, b'x']).await.1, 1002);
}
