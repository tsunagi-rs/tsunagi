<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/banner-dark.svg">
  <img src="assets/banner-light.svg" alt="tsunagi" width="460">
</picture>

### The joy of ElysiaJS, tied into Rust.

One type gives you parsing, validation, JSON and OpenAPI docs.<br>
Handlers stay plain functions.

[Quick start](#quick-start) ·
[Tour](#a-short-tour) ·
[Coming from Elysia](#coming-from-elysia) ·
[Roadmap](#roadmap)

</div>

---

```rust,no_run
use tsunagi::{Body, OpenApi, Tsunagi, model};

#[model]
struct User {
    #[t(min_length = 3)]
    name: String,
    #[t(minimum = 18)]
    age: u8,
}

#[tokio::main]
async fn main() -> std::io::Result<()> {
    Tsunagi::new()
        .plugin(OpenApi::new("My API", "1.0.0"))
        .get("/", || "Hello tsunagi")
        .post("/users", |user: Body<User>| user.0)
        .listen("127.0.0.1:3000")
        .await
}
```

That is a complete app. Send it nonsense and it tells you all that is wrong at once:

```console
$ curl -s localhost:3000/users --json '{ "name": "al", "age": 7 }' | jq
{
  "type": "validation",
  "on": "body",
  "property": "/name",
  "message": "must have at least 3 characters",
  "errors": [
    { "path": "/name", "message": "must have at least 3 characters" },
    { "path": "/age", "message": "must be at least 18" }
  ]
}
```

And <http://localhost:3000/openapi> has interactive documentation of it.

## Why tsunagi

- 🪢 **One source of truth.** `#[model]` turns a struct into parser, validator, JSON response and
  OpenAPI schema.
- 🎯 **Ask for what you need.** Handlers and hooks are plain functions, sync or async. Their
  arguments say what they use.
- 🔍 **Mistakes surface at startup.** Forgotten state, a value nobody derives, conflicting routes,
  `Params` that do not fit the path: the app refuses to start and lists them all.
- 🧩 **Everything is a plugin.** An app can be used inside another one, with hooks that stay where
  they belong.
- 🧪 **Tests without a server.** `app.handle(request)` is all it takes.
- 🔒 **Careful by default.** Internal errors stay in the log, bodies are limited, and clients that
  stall while sending headers are dropped.

> **繋ぎ** *(tsunagi)* means a tie or link. That there is an *unagi*, an eel, in the name is
> a happy accident. It has been in the logo ever since.

## Quick start

tsunagi is young and not on crates.io yet. It needs Rust 1.88 or newer.

```sh
cargo add tsunagi --git https://github.com/JustKatze/tsunagi
cargo add tokio --features full
```

Or try the example, a small user API with login:

```sh
git clone https://github.com/JustKatze/tsunagi && cd tsunagi
cargo run --example users
```

## A short tour

### Input

Text from the path, query, headers and forms is converted to the types you ask for.

```rust
use tsunagi::{Params, Query, Tsunagi, model};

#[model]
struct Search {
    /// Doc comments end up in the documentation.
    q: Option<String>,
    #[t(maximum = 100)]
    limit: Option<u32>,
    #[serde(default)]
    tag: Vec<String>, // ?tag=a&tag=b
}

let app = Tsunagi::new()
    .get("/double/:n", |n: Params<u32>| *n * 2)
    .get("/search", |search: Query<Search>| search.0)
    .get("/files/*", |path: Params<String>| format!("file {}", *path));
# app.build();
```

Constraints: `min_length`, `max_length`, `pattern`, `format`, `minimum`, `maximum`, `min_items` and
`max_items`. A constraint on the wrong type, or an invalid pattern, does not compile.

### Hooks

`derive` and `resolve` compute values per request, `guard` limits hooks to some routes.

```rust
use tsunagi::{Derived, HeaderMap, Tsunagi, status};

#[derive(Clone)]
struct User(String);

let app = Tsunagi::new()
    .get("/", || "for everyone")
    .guard(|app| {
        app.resolve(|headers: HeaderMap| {
            match headers.get("x-user").and_then(|name| name.to_str().ok()) {
                Some(name) => Ok(User(name.to_owned())),
                None => Err(status(401, "Who are you?")),
            }
        })
        .get("/me", |user: Derived<User>| format!("Hi {}", user.0.0))
    });
# app.build();
```

### Errors

`?` works with any error. The client sees a plain 500 unless you say otherwise.

```rust
use tsunagi::{Error, ErrorCode, Tsunagi, status};

let app = Tsunagi::new()
    .on_error(|error: Error| match error.code() {
        ErrorCode::NotFound => Some(status(404, "Nothing here")),
        _ => None, // the default answer
    })
    .get("/config", || std::fs::read_to_string("config.toml"));
# app.build();
```

### Plugins and state

```rust
use std::sync::atomic::{AtomicU64, Ordering};
use tsunagi::{Cors, State, Tsunagi};

fn counter() -> Tsunagi {
    Tsunagi::named("counter")
        .state(AtomicU64::new(0))
        .get("/count", |hits: State<AtomicU64>| hits.fetch_add(1, Ordering::Relaxed))
}

let app = Tsunagi::new()
    .plugin(Cors::origins(["https://example.com"]))
    .group("/api", |app| app.plugin(counter()));
# app.build();
```

### Tests

```rust
use tsunagi::{Request, Tsunagi};

# #[tokio::main(flavor = "current_thread")] async fn main() {
let app = Tsunagi::new().get("/", || "hi").build();
let response = app.handle(Request::get("/").body("").unwrap()).await;

assert_eq!(response.status(), 200);
assert_eq!(response.into_body().text().await.unwrap(), "hi");
# }
```

## Lifecycle

```mermaid
flowchart LR
    A([request]) --> B[on_request] --> C{{routing}} --> D[on_transform<br>derive] --> E{{validation}}
    E --> F[on_before_handle<br>resolve] --> G([handler]) --> H[on_after_handle] --> I[map_response]
    I --> J([response]) --> K[on_after_response]
```

A failure anywhere goes to `on_error`. As in Elysia, hooks apply to routes added *after* them and
stay within their instance. `as_scoped` hands them to the instance using the plugin, `as_global` to
all further up. Only `on_request` always applies to the whole app.

## Coming from Elysia

Where an Elysia handler destructures the context, a tsunagi handler asks for typed arguments.

| Elysia | tsunagi |
| --- | --- |
| `new Elysia()` | `Tsunagi::new()` |
| `new Elysia({ name, seed })` | `Tsunagi::named(name)`, `Tsunagi::named_with(name, seed)` |
| `t.Object({ … })` | `#[model] struct …` with `#[t(…)]` |
| `({ body, query, params, headers })` | `Body<T>`, `Query<T>`, `Params<T>`, `Headers<T>` |
| `({ cookie, set, store })` | `Cookies`, `Set`, `State<T>` |
| `.state()`, `.decorate()` | `.state()`, one value per type |
| `.derive()`, `.resolve()` | the same, read as `Derived<T>` |
| `return status(401, …)`, `throw status(401, …)` | `status(401, …)`, `Err(status(401, …))` |
| `.get(path, handler, { beforeHandle, detail })` | `.get_with(path, handler, \|r\| r.before_handle(…).summary(…))` |
| `.use(plugin)` | `.plugin(plugin)` |
| `.group()`, `.guard()` | the same |
| `.as('scoped')`, `.as('global')` | `.as_scoped()`, `.as_global()` |

Some things differ on purpose:

- Messages of unexpected errors are logged, not sent to the client.
- All `map_response` hooks run, each on the result of the one before.
- Two routes for the same method and path are an error, instead of the last one winning.
- `Cors::any()` cannot be combined with credentials.

## Roadmap

- [x] Routing, validation, lifecycle hooks, plugins with scopes
- [x] OpenAPI, CORS, cookies, streaming bodies, HTTP/1 and HTTP/2
- [ ] WebSockets
- [ ] Server-sent events
- [ ] Multipart uploads
- [ ] Signed cookies
- [ ] Macros and tracing hooks
- [ ] A typed client like Eden

tsunagi is an independent project and not affiliated with ElysiaJS.
