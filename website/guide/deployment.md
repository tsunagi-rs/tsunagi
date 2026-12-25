# Deployment

A release build is a single binary:

```sh
cargo build --release
```

In a container, listen on `0.0.0.0` instead of `127.0.0.1`, or nobody outside can reach it.

## Stopping gracefully

`listen` runs until the process is killed. With `serve` you decide when to stop, and open requests may finish first:

```rust,no_run
use tokio::net::TcpListener;
use tsunagi::Tsunagi;

#[tokio::main]
async fn main() -> std::io::Result<()> {
    let app = Tsunagi::new().get("/", || "Hello").build();
    let listener = TcpListener::bind("0.0.0.0:3000").await?;
    let stop = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    app.serve(listener, stop).await
}
```

After the signal, no new connections are accepted. Requests and `on_after_response` hooks have up to 30 seconds. WebSockets and event streams are asked to end right away.

Docker and systemd send `SIGTERM`, which `ctrl_c` does not cover. On Unix, wait for it with `tokio::signal::unix`.

## Behind a proxy

tsunagi speaks HTTP/1.1 and HTTP/2, without TLS. Put a reverse proxy such as Caddy or nginx in front for HTTPS. `RemoteAddr` is then the address of the proxy; the client's is in a header the proxy sets.

For [WebSockets](./websockets) through nginx, pass on the `Upgrade` and `Connection` headers. Caddy does so by itself.

## CORS

Browsers only let other origins use your API if you allow it:

```rust
use tsunagi::{Cors, Tsunagi};

let app = Tsunagi::new()
    .plugin(Cors::origins(["https://example.com"]).credentials())
    .get("/", || "Hello");
# app.build();
```

`credentials` allows cookies. `Cors::any()` allows every origin, but never in combination with credentials: every website could then act in the name of your users.

## Logs

tsunagi reports through [tracing](https://docs.rs/tracing). Show it with `tracing-subscriber`:

```sh
cargo add tracing-subscriber
```

```rust,no_run
tracing_subscriber::fmt().init();
```

You get errors with method and path. For a line per request, add an `on_after_response` hook, as shown in [Lifecycle](./lifecycle).

## Built-in limits

| What | Limit |
| --- | --- |
| body or WebSocket message | 2 MiB, see `body_limit` |
| time to send the headers | 30 seconds |
| shutdown | 30 seconds |
| idle WebSocket | asked every 30 seconds, closed without an answer |

There is no limit for how long a handler takes, nor for how many requests a client sends. Your proxy can take care of the latter.
