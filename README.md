<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/banner-dark.svg">
  <img src="assets/banner-light.svg" alt="tsunagi" width="460">
</picture>

### The joy of ElysiaJS, tied into Rust.

One type gives you parsing, validation, JSON, OpenAPI docs and a typed client.<br>
Handlers stay plain functions.

[Website and guide](https://justkatze.github.io/tsunagi/) ·
[Quick start](#quick-start) ·
[Tour](#a-short-tour) ·
[TypeScript client](#a-typed-client-for-your-frontend) ·
[Coming from Elysia](#coming-from-elysia)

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
- 🌉 **Typed up to the browser.** `app.typescript()` generates a client for your frontend, in the style
  of Eden.
- ⚡ **Realtime included.** WebSockets with typed messages and topics, and server-sent events.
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

The package is called `tsunagi-web`, in code it is just `tsunagi`. It needs Rust 1.88 or newer.

```sh
cargo add tsunagi-web
cargo add tokio --features full
```

Or try an example, a small user API with login and a chat:

```sh
git clone https://github.com/JustKatze/tsunagi && cd tsunagi
cargo run --example users
cargo run --example chat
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

Constraints: `min_length`, `max_length`, `pattern`, `format`, `minimum`, `maximum`, `min_items`,
`max_items`, and for uploads `max_size` and `content_type`. A constraint on the wrong type, or an invalid pattern, does not compile.

### Uploads

A `File` in a model is read from a multipart form.

```rust
use tsunagi::{Body, File, Tsunagi, model};

#[model]
struct Upload {
    title: String,
    #[t(max_size = 5_000_000, content_type = "image/*")]
    picture: File,
}

let app = Tsunagi::new().post_with(
    "/pictures",
    |upload: Body<Upload>| format!("{}: {} bytes", upload.title, upload.picture.data.len()),
    |route| route.body_limit(6_000_000).summary("Upload a picture"),
);
# app.build();
```

### WebSockets

Messages are typed and validated like everything else. Topics connect the clients with each other.

```rust
use tsunagi::{Error, Params, Tsunagi, WebSocket, model};

#[model]
struct Message {
    name: String,
    #[t(max_length = 500)]
    text: String,
}

let app = Tsunagi::new().ws(
    "/rooms/:room",
    |mut ws: WebSocket<Message>, room: Params<String>| async move {
        ws.subscribe(&*room);
        while let Some(message) = ws.recv().await? {
            ws.publish(&room, &message)?;
        }
        Ok::<_, Error>(())
    },
);
# app.build();
```

Any other handler can take `Topics` to publish as well.

### Server-sent events

```rust
use std::time::Duration;
use tsunagi::{Tsunagi, sse};

let app = Tsunagi::new().get("/countdown", || {
    sse(|events| async move {
        for n in (0..10).rev() {
            events.send(n.to_string()).await;
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    })
});
# app.build();
```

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

Hooks for single routes go into `get_with` and friends. Being plain functions, they can be reused:

```rust
use tsunagi::{RouteOptions, SignedCookies, Tsunagi, status};

fn members_only(route: RouteOptions) -> RouteOptions {
    route.tag("members").before_handle(|cookies: SignedCookies| {
        cookies.get("user").is_none().then(|| status(401, "Log in first"))
    })
}

let app = Tsunagi::new()
    .cookie_secrets(["load at least 32 bytes from somewhere safe"])
    .get("/login", |cookies: SignedCookies| cookies.set(("user", "eel")))
    .get_with("/news", || "Members only", members_only);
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

## A typed client for your frontend

```rust,no_run
# let app = tsunagi::Tsunagi::new().build();
std::fs::write("web/src/api.ts", app.typescript())?;
# Ok::<_, std::io::Error>(())
```

That is a single file without dependencies. Do it in a test, and it can never be out of date.

```ts
import { client } from './api'

const api = client('https://api.example.com')

const { data, error } = await api.users({ id: 1 }).get()
if (error) throw new Error(`failed with ${error.status}`)
data.name // typed

await api.pictures.post({ title: 'Me', picture: input.files[0] })

for await (const { data } of (await api.countdown.get()).data ?? []) console.log(data)

const room = api.rooms({ room: 'lobby' }).subscribe()
room.subscribe((message) => console.log(message.text))
room.send({ name: 'eel', text: 'Hello' })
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

Take `Trace` as an argument to see how long each stage took, or add the `ServerTiming` plugin to see
it in the browser.

## Coming from Elysia

Where an Elysia handler destructures the context, a tsunagi handler asks for typed arguments.

| Elysia | tsunagi |
| --- | --- |
| `new Elysia()` | `Tsunagi::new()` |
| `new Elysia({ name, seed })` | `Tsunagi::named(name)`, `Tsunagi::named_with(name, seed)` |
| `t.Object({ … })` | `#[model] struct …` with `#[t(…)]` |
| `({ body, query, params, headers })` | `Body<T>`, `Query<T>`, `Params<T>`, `Headers<T>` |
| `({ cookie, set, store })` | `Cookies` or `SignedCookies`, `Set`, `State<T>` |
| `.state()`, `.decorate()` | `.state()`, one value per type |
| `.derive()`, `.resolve()` | the same, read as `Derived<T>` |
| `return status(401, …)`, `throw status(401, …)` | `status(401, …)`, `Err(status(401, …))` |
| `.get(path, handler, { beforeHandle, detail })` | `.get_with(path, handler, \|r\| r.before_handle(…).summary(…))` |
| `.macro()` | a function used with `.get_with(path, handler, function)` |
| `.ws(path, { message(ws, message) { … } })` | `.ws(path, \|mut ws: WebSocket<T>\| async move { … })` |
| `function* () { yield sse(…) }` | `sse(\|events\| async move { events.send(…).await })` |
| `.trace()` | `Trace` as an argument |
| `t.File()` | `File` |
| `treaty<App>(url)` | `client(url)` from `app.typescript()` |
| `.use(plugin)` | `.plugin(plugin)` |
| `.group()`, `.guard()` | the same |
| `.as('scoped')`, `.as('global')` | `.as_scoped()`, `.as_global()` |

Some things differ on purpose:

- Messages of unexpected errors are logged, not sent to the client.
- All `map_response` hooks run, each on the result of the one before.
- Two routes for the same method and path are an error, instead of the last one winning.
- `Cors::any()` cannot be combined with credentials.

## Good to know

- `Topics` connect the clients of one process. Behind a load balancer, use something like Redis to
  pass messages between processes.
- Uploads are kept in memory, up to the body limit.
- WebSockets work over HTTP/1.1, which browsers use for them unless told otherwise. TLS is left to a
  reverse proxy.

## License

[MIT](LICENSE)

tsunagi is an independent project and not affiliated with ElysiaJS.
