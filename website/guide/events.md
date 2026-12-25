# Server-sent events

If only the server has something to say, server-sent events are simpler than a WebSocket. Browsers support them with `EventSource` and reconnect on their own.

```rust
use std::time::Duration;
use tsunagi::{Tsunagi, sse};

let app = Tsunagi::new().get("/countdown", || {
    sse(|events| async move {
        for n in (0..=10).rev() {
            events.send(n.to_string()).await;
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    })
});
# app.build();
```

The function runs as long as the client listens. When the client leaves, it is dropped at its current `await`, so an endless loop is fine.

```js
new EventSource('/countdown').onmessage = ({ data }) => console.log(data)
```

## More than text

An `Event` can carry JSON, a name and an ID:

```rust
use tsunagi::{Event, HeaderMap, Tsunagi, model, sse};

#[model]
struct Progress {
    percent: u8,
}

let app = Tsunagi::new().get("/progress", |headers: HeaderMap| {
    // After a lost connection, browsers send the last ID they got.
    let last = headers.get("last-event-id").and_then(|id| id.to_str().ok()?.parse().ok());
    sse(move |events| async move {
        for percent in last.unwrap_or(0)..=100u8 {
            let Ok(event) = Event::json(&Progress { percent }) else { break };
            events.send(event.event("progress").id(percent.to_string())).await;
        }
    })
});
# app.build();
```

If you already have a stream, `Sse::new(stream)` sends its items.

A comment is sent every 15 seconds if nothing else happens, so that proxies keep the connection open.
