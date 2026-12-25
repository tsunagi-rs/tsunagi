# WebSockets

`ws` adds a route for a WebSocket. The handler runs as long as the connection.

```rust
use tsunagi::{Error, Tsunagi, WebSocket};

let app = Tsunagi::new().ws("/echo", |mut ws: WebSocket| async move {
    while let Some(message) = ws.recv().await? {
        ws.send(message).await?;
    }
    Ok::<_, Error>(())
});
# app.build();
```

`recv` returns `None` when the client has left. When the handler returns, the connection is closed.

## Typed messages

`WebSocket<In, Out>` receives `In` and sends `Out`. [Models](./models) travel as JSON and are validated, `String` and `Bytes` are sent as they are. With one type, it is used for both directions.

```rust
use tsunagi::{Error, Tsunagi, WebSocket, model};

#[model]
struct Guess {
    #[t(minimum = 1, maximum = 100)]
    number: u32,
}

#[model]
#[serde(rename_all = "lowercase")]
enum Hint {
    Higher,
    Lower,
    Correct,
}

let app = Tsunagi::new().ws("/game", |mut ws: WebSocket<Guess, Hint>| async move {
    while let Some(guess) = ws.recv().await? {
        let hint = match guess.number {
            ..42 => Hint::Higher,
            42 => Hint::Correct,
            _ => Hint::Lower,
        };
        ws.send(hint).await?;
    }
    Ok::<_, Error>(())
});
# app.build();
```

A message that does not fit is an error from `recv`. With `?`, the connection is closed and the client learns why. Without it, you can answer and go on.

## Topics

Clients can subscribe to topics and publish to them. This is a whole chat:

```rust
use tsunagi::{Body, Error, Params, Topics, Tsunagi, WebSocket, model};

#[model]
struct Message {
    name: String,
    #[t(max_length = 500)]
    text: String,
}

let app = Tsunagi::new()
    .ws("/rooms/:room", |mut ws: WebSocket<Message>, room: Params<String>| async move {
        ws.subscribe(&*room);
        while let Some(message) = ws.recv().await? {
            ws.publish(&room, &message)?; // to all others
        }
        Ok::<_, Error>(())
    })
    // Any handler can publish, here to everyone in the room.
    .post("/rooms/:room", |room: Params<String>, message: Body<Message>, topics: Topics| {
        topics.publish(&room, &message.0).map(|reached| format!("{reached} clients"))
    });
# app.build();
```

What is published reaches a client while its handler waits in `recv`. A client that does not keep up misses messages.

Topics connect the clients of one process. If you run several, pass messages between them with something like Redis and publish what arrives.

## Doing two things at once

`recv` can be used in `tokio::select!` without losing messages:

```rust
use std::time::Duration;
use tsunagi::{Error, Tsunagi, WebSocket};

let app = Tsunagi::new().ws("/ticker", |mut ws: WebSocket| async move {
    let mut clock = tokio::time::interval(Duration::from_secs(1));
    loop {
        tokio::select! {
            message = ws.recv() => match message? {
                Some(message) => ws.send(format!("you said {message}")).await?,
                None => return Ok::<_, Error>(()),
            },
            _ = clock.tick() => ws.send("tick".into()).await?,
        }
    }
});
# app.build();
```

## Who may connect

Hooks run before the connection is established, so authentication works as for any other route.

::: warning
Browsers let every website open a WebSocket to your server and send your users' cookies along. If you rely on cookies, add [`Cors::origins`](./deployment#cors), which also refuses WebSockets from other origins.
:::

Clients that disappear without a word are noticed within about a minute. Messages are limited like bodies; change it with `ws_with` and `body_limit`.
