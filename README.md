# tsunagi

An ergonomic web framework for Rust, modelled after [ElysiaJS](https://elysiajs.com).
Declare your types once and get parsing, validation and OpenAPI documentation
from them.

```rust,no_run
use tsunagi::{Body, OpenApi, Params, Tsunagi, model};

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
        .get("/double/:n", |n: Params<u32>| *n * 2)
        .post("/users", |user: Body<User>| async move { user.0 })
        .listen("127.0.0.1:3000")
        .await
}
```

See [`examples/users.rs`](examples/users.rs) for a larger app:
`cargo run --example users`.

## Coming from Elysia

Where an Elysia handler destructures the context, a tsunagi handler asks for
typed arguments. Hooks take the same arguments as handlers.

| Elysia | tsunagi |
| --- | --- |
| `new Elysia()`, `new Elysia({ name })` | `Tsunagi::new()`, `Tsunagi::named(name)` |
| `t.Object({ … })` | `#[model] struct …` with `#[t(…)]` constraints |
| `({ body, query, params, headers })` | `Body<T>`, `Query<T>`, `Params<T>`, `Headers<T>` |
| `({ cookie, set, store })` | `Cookies`, `Set`, `State<T>` |
| `.state()`, `.decorate()` | `.state()`, one value per type |
| `.derive()`, `.resolve()` | the same, read as `Derived<T>` |
| `status(401, "…")` | `status(401, "…")`; as `Err(…)` it goes through `on_error` |
| `.get(path, handler, { beforeHandle, detail })` | `.get_with(path, handler, \|route\| route.before_handle(…).summary(…))` |
| `.use(plugin)` | `.plugin(plugin)` |
| `.group()`, `.guard()` | the same |
| `.as('scoped')`, `.as('global')` | `.as_scoped()`, `.as_global()` |
| `app.handle(request)` | `app.build().handle(request).await` |

## Lifecycle

`on_request` → routing → body → `on_transform` / `derive` → validation →
`on_before_handle` / `resolve` → handler → `on_after_handle` → `map_response` →
`on_after_response`. A failure anywhere goes to `on_error`.

As in Elysia, hooks apply to routes added *after* them and stay within their
instance unless it is lifted with `as_scoped` or `as_global`. `on_request`
always applies to the whole app.

## Deliberate differences

- Building the app fails if a handler needs state or a derived value that nothing
  provides, if routes conflict, or if `Params` does not fit the path.
- Messages of unexpected errors are logged, not sent to the client.
- All `map_response` hooks run, each on the result of the one before.
- `Cors::any()` cannot be combined with credentials.

## Not there yet

WebSockets, server-sent events, multipart uploads, signed cookies, macros,
tracing hooks and a typed client like Eden.
