# Lifecycle

Every request passes through the same stages. Hooks let you step in at each of them.

<Lifecycle />

| Hook | Runs | Can |
| --- | --- | --- |
| `on_request` | before a route is looked up | answer |
| `on_transform` | before validation | fail |
| `derive` | before validation | compute a value |
| `on_before_handle` | after validation | answer instead of the handler |
| `resolve` | after validation | compute a value or fail |
| `on_after_handle` | after the handler | replace the response |
| `map_response` | after that | transform the response |
| `on_error` | when anything fails | answer |
| `on_after_response` | once the response is sent | do things in the background |

Hooks are functions like handlers and take the same arguments.

```rust
use tsunagi::{HeaderMap, Set, Trace, Tsunagi, Uri, status};

let app = Tsunagi::new()
    .on_before_handle(|headers: HeaderMap| {
        // `None` goes on to the handler.
        headers.get("x-api-key").is_none().then(|| status(401, "Key required"))
    })
    .on_after_handle(|set: Set| {
        set.header("x-powered-by", "eels");
    })
    .on_after_response(|uri: Uri, trace: Trace| println!("{uri} took {:?}", trace.total()))
    .get("/", || "Hello");
# app.build();
```

To answer from a hook, return an `Option` of a response. To fail, return a `Result`; the error then goes through `on_error`.

## Order matters

Hooks apply to the routes added **after** them:

```rust
use tsunagi::{Tsunagi, status};

let app = Tsunagi::new()
    .get("/open", || "no check here")
    .on_before_handle(|| Some(status(403, "Closed")))
    .get("/closed", || "never reached");
# app.build();
```

The exception is `on_request`, which runs before there is a route and so applies to the whole app.

## Values for each request

`derive` and `resolve` compute a value that handlers and later hooks take as `Derived<T>`. `resolve` runs after validation and may fail, which makes it the place for authentication:

```rust
use tsunagi::{Derived, HeaderMap, Tsunagi, status};

#[derive(Clone)]
struct User(String);

let app = Tsunagi::new()
    .get("/", || "for everyone")
    .guard(|app| {
        app.resolve(|headers: HeaderMap| async move {
            match headers.get("x-user").and_then(|name| name.to_str().ok()) {
                Some(name) => Ok(User(name.to_owned())),
                None => Err(status(401, "Who are you?")),
            }
        })
        .get("/me", |user: Derived<User>| format!("Hi {}", user.0.0))
    });
# app.build();
```

`guard` keeps the hook to the routes inside.

If nothing provides the value a handler asks for, the app does not start. Hooks that may run without it, such as `on_error`, take an `Option<Derived<T>>`.

## Only one route

Use the `_with` variant of a method. The hooks have the same names there, without `on_`:

```rust
use tsunagi::{RouteOptions, SignedCookies, Tsunagi, status};

fn members_only(route: RouteOptions) -> RouteOptions {
    route.tag("members").before_handle(|cookies: SignedCookies| {
        cookies.get("user").is_none().then(|| status(401, "Log in first"))
    })
}

let app = Tsunagi::new()
    .cookie_secrets(["load at least 32 bytes from somewhere safe"])
    .get_with("/news", || "Members only", members_only)
    .get_with("/archive", || "Old news", |route| route.with(members_only).deprecated());
# app.build();
```

As options are plain functions, you can give them names, parameters and reuse them. That is what macros are for in Elysia.

## How long things take

Take `Trace` as an argument to see the time spent in each stage. The `ServerTiming` plugin sends it along, so that you see it in the network tab of your browser. It tells everyone, so keep it to development.

```rust
use tsunagi::{ServerTiming, Tsunagi};

let mut app = Tsunagi::new();
if cfg!(debug_assertions) {
    app = app.plugin(ServerTiming);
}
let app = app.get("/", || "Hello");
# app.build();
```
