# Responses

Return what you want to send.

```rust
use tsunagi::{Html, Tsunagi, model, redirect, status};

#[model]
struct User {
    name: String,
}

let app = Tsunagi::new()
    .get("/text", || "plain text")
    .get("/number", || 42)
    .get("/json", || User { name: "Mio".into() })
    .get("/list", || vec![User { name: "Mio".into() }])
    .get("/page", || Html("<h1>Hello</h1>"))
    .get("/old", || redirect("/new"))
    .get("/teapot", || status(418, "I'm a teapot"))
    .get("/nothing", || ());
# app.build();
```

| Type | Sent as |
| --- | --- |
| text, numbers, `bool` | `text/plain` |
| models, `Vec` and maps of them, `serde_json::Value` | JSON |
| `Json(value)` | JSON, for anything else with a schema |
| `Html(text)` | `text/html` |
| `Bytes` | `application/octet-stream` |
| `StatusCode` | the status with its name |
| `Result<T, E>` | `T`, or the [error](./errors) |
| `sse(…)` | [server-sent events](./events) |

## Status and headers

`status(201, value)` sets the status of one response. With `Set` you change status and headers from anywhere, including hooks:

```rust
use tsunagi::{Set, Tsunagi};

let app = Tsunagi::new().post("/jobs", |set: Set| {
    set.status(202).header("location", "/jobs/7");
    "started"
});
# app.build();
```

A status from `Set` applies unless the handler returns another one or fails.

## Different answers

If a handler has several outcomes, return a `Result`. Both sides can be any response:

```rust
use tsunagi::{Params, Status, Tsunagi, model, status};

#[model]
struct User {
    name: String,
}

fn find(id: Params<u64>) -> Result<User, Status<&'static str>> {
    match *id {
        1 => Ok(User { name: "Mio".into() }),
        _ => Err(status(404, "No such user")),
    }
}

let app = Tsunagi::new().get("/users/:id", find);
# app.build();
```

## Streaming

For large or slow content, build a response from a stream of chunks:

```rust
use futures_util::stream;
use tsunagi::{Bytes, Response, ResponseBody, Tsunagi};

let app = Tsunagi::new().get("/numbers", || {
    let chunks = (0..1000).map(|n| Ok::<_, std::io::Error>(Bytes::from(format!("{n}\n"))));
    Response::new(ResponseBody::stream(stream::iter(chunks)))
});
# app.build();
```
