# Plugins and state

An app can be used inside another one. That is all a plugin is.

```rust
use tsunagi::Tsunagi;

fn users() -> Tsunagi {
    Tsunagi::new()
        .get("/", || "all users")
        .get("/:id", || "one user")
}

let app = Tsunagi::new().group("/users", |app| app.plugin(users()));
# app.build();
```

Besides apps, `plugin` accepts functions from `Tsunagi` to `Tsunagi`, and ready-made plugins: [`OpenApi`](./openapi), [`Cors`](./deployment#cors) and [`ServerTiming`](./lifecycle#how-long-things-take).

## State

`state` shares a value with all handlers. There is one value per type.

```rust
use std::sync::atomic::{AtomicU64, Ordering};
use tsunagi::{State, Tsunagi};

#[derive(Default)]
struct Hits(AtomicU64);

let app = Tsunagi::new()
    .state(Hits::default())
    .get("/", |hits: State<Hits>| hits.0.fetch_add(1, Ordering::Relaxed) + 1);
# app.build();
```

Requests are handled at the same time, so use atomics or locks for what changes. Database pools can usually be shared as they are. If a handler takes a state nobody registered, the app does not start.

State from a plugin is available in the whole app.

## Where hooks apply

Hooks of a plugin stay in the plugin, so that using one never changes your own routes by surprise. If they are meant for the outside, say so:

| | Applies to |
| --- | --- |
| by default | the plugin and the plugins it uses |
| `as_scoped()` | also the app using the plugin |
| `as_global()` | also all apps further up |

```rust
use tsunagi::{Derived, HeaderMap, Tsunagi, status};

#[derive(Clone)]
struct User(String);

fn auth() -> Tsunagi {
    Tsunagi::named("auth")
        .resolve(|headers: HeaderMap| {
            match headers.get("x-user").and_then(|name| name.to_str().ok()) {
                Some(name) => Ok(User(name.to_owned())),
                None => Err(status(401, "Who are you?")),
            }
        })
        .as_scoped()
}

let app = Tsunagi::new()
    .get("/", || "open")
    .plugin(auth())
    .get("/me", |user: Derived<User>| user.0.0);
# app.build();
```

As always, the hooks only apply to routes added after the plugin.

## Names

If several parts of your app use the same plugin, its hooks would run several times per request. Give it a name with `Tsunagi::named`, and they run once.

Plugins with settings need `named_with`, because two uses may differ:

```rust
use tsunagi::{Tsunagi, status};

fn require(role: &'static str) -> Tsunagi {
    Tsunagi::named_with("require", role)
        .on_before_handle(move || (role != "admin").then(|| status(403, "Not allowed")))
        .as_scoped()
}

let app = Tsunagi::new().plugin(require("admin")).get("/", || "welcome");
# app.build();
```

::: warning
With the same name and seed, only the first plugin counts. Make sure that the seed covers all settings, above all where permissions are involved.
:::
