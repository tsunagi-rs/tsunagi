# Errors

`?` works in handlers with every error type. The client sees a plain 500.

```rust
use tsunagi::Tsunagi;

let app = Tsunagi::new().get("/config", || std::fs::read_to_string("config.toml"));
# app.build();
```

The message of such an error is logged and not sent, as it may contain things that are nobody's business. A handler that panics is answered the same way.

If a handler has several kinds of errors, use tsunagi's `Error`, which all of them convert into:

```rust
use tsunagi::{Error, Params, Tsunagi, status};

async fn read(name: Params<String>) -> Result<String, Error> {
    if name.contains(['/', '\\']) || name.starts_with('.') {
        return Err(status(400, "Not a file name").into());
    }
    Ok(tokio::fs::read_to_string(format!("notes/{}", *name)).await?)
}

let app = Tsunagi::new().get("/notes/:name", read);
# app.build();
```

## Handling errors

`on_error` sees everything that fails: unknown paths, invalid input and errors from handlers. Return `Some` to answer, or `None` to leave it to the next hook and finally to tsunagi.

```rust
use tsunagi::{Error, ErrorCode, Tsunagi, status};

let app = Tsunagi::new()
    .on_error(|error: Error| match error.code() {
        ErrorCode::NotFound => Some(status(404, "Nothing here".to_owned())),
        ErrorCode::Validation => Some(status(422, error.message().to_owned())),
        _ => None,
    })
    .get("/", || "Hello");
# app.build();
```

| Code | Default status | When |
| --- | --- | --- |
| `NotFound` | 404 | no route matches |
| `Parse` | 400, 413 or 415 | the body cannot be read |
| `Validation` | 422 | the input does not fit |
| `Status(code)` | that code | you returned `Err(status(…))` |
| `Internal` | 500 | any other error |

Your own error types can be recognized with `downcast_ref`:

```rust
use tsunagi::{Error, Tsunagi, status};

#[derive(Debug)]
struct OutOfStock;

impl std::fmt::Display for OutOfStock {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("out of stock")
    }
}
impl std::error::Error for OutOfStock {}

let app = Tsunagi::new()
    .on_error(|error: Error| {
        error.downcast_ref::<OutOfStock>().map(|_| status(409, "Sorry, sold out"))
    })
    .post("/orders", || Err::<&str, _>(OutOfStock));
# app.build();
```

Like other hooks, `on_error` applies to the routes after it. For requests without a route, those of the outermost app are used.

## Return or fail

`status` can be returned in two ways:

- As a normal value, it is the answer. `on_after_handle` runs, `on_error` does not.
- As `Err(status(…))`, the request has failed and passes through `on_error`.
