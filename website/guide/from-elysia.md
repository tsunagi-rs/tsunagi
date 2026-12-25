# Coming from Elysia

The ideas are the same, the types are Rust's. Where an Elysia handler takes apart the context, a tsunagi handler asks for typed arguments.

In Elysia:

```ts
import { Elysia, t } from 'elysia'

new Elysia()
  .post('/users/:id', ({ params, body }) => `${params.id}: ${body.name}`, {
    params: t.Object({ id: t.Number() }),
    body: t.Object({ name: t.String({ minLength: 3 }) }),
  })
  .listen(3000)
```

In tsunagi:

```rust,no_run
use tsunagi::{Body, Params, Tsunagi, model};

#[model]
struct User {
    #[t(min_length = 3)]
    name: String,
}

#[tokio::main]
async fn main() -> std::io::Result<()> {
    Tsunagi::new()
        .post("/users/:id", |id: Params<u32>, user: Body<User>| format!("{}: {}", *id, user.name))
        .listen("127.0.0.1:3000")
        .await
}
```

## Dictionary

| Elysia | tsunagi |
| --- | --- |
| `new Elysia()` | `Tsunagi::new()` |
| `new Elysia({ name, seed })` | `Tsunagi::named(name)`, `Tsunagi::named_with(name, seed)` |
| `t.Object({ … })` | `#[model] struct …` with `#[t(…)]` |
| `({ body, query, params, headers })` | `Body<T>`, `Query<T>`, `Params<T>`, `Headers<T>` |
| `({ cookie, set, store })` | `Cookies` or `SignedCookies`, `Set`, `State<T>` |
| `.state()`, `.decorate()` | `.state()`, one value per type |
| `.derive()`, `.resolve()` | the same, read as `Derived<T>` |
| `return status(401, …)` | `status(401, …)` |
| `throw status(401, …)` | `Err(status(401, …))` |
| `.get(path, handler, { … })` | `.get_with(path, handler, \|route\| …)` |
| `.macro()` | a function used as route options |
| `.ws(path, { message(ws, message) { … } })` | `.ws(path, \|mut ws: WebSocket<T>\| async move { … })` |
| `yield sse(…)` | `events.send(…).await` inside of `sse` |
| `.trace()` | `Trace` as an argument |
| `t.File()` | `File` |
| `.use(plugin)` | `.plugin(plugin)` |
| `.group()`, `.guard()` | the same |
| `.as('scoped')`, `.as('global')` | `.as_scoped()`, `.as_global()` |
| `app.handle(request)` | `app.build().handle(request).await` |
| `treaty<App>(url)` | `client(url)` from `app.typescript()` |

## Different on purpose

- **Mistakes stop the start.** Missing state, values nobody derives and conflicting routes are reported when the app is built. In Elysia, the last of two equal routes wins.
- **Errors stay private.** Messages of unexpected errors are logged and not sent.
- **All `map_response` hooks run**, each on the result of the one before. In Elysia, the first one returning something ends it.
- **CORS is closed.** `Cors::any()` cannot be combined with credentials.

## Not there

- Validating responses at runtime. The compiler has already checked their types.
- A client that infers its types without a generated file. Rust types do not exist in TypeScript, so there has to be one.
- `parse` hooks for your own body formats. Take `Bytes` and parse them yourself.
