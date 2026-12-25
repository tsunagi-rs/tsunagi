# Routing

A route is a method, a path and a handler.

```rust
use tsunagi::{Method, Tsunagi};

let app = Tsunagi::new()
    .get("/", || "read")
    .post("/", || "create")
    .put("/", || "replace")
    .patch("/", || "change")
    .delete("/", || "remove")
    .route(Method::TRACE, "/", || "any method you like")
    .all("/anything", |method: Method| format!("you sent {method}"));
# app.build();
```

`all` matches whatever method has no route of its own. A `HEAD` request is answered like `GET`, without the content.

## Paths

| Pattern | Matches | Parameters |
| --- | --- | --- |
| `/users` | `/users` and `/users/` | |
| `/users/:id` | `/users/7` | `id` |
| `/posts/:page?` | `/posts` and `/posts/2` | `page`, if there |
| `/files/*` | `/files/a/b.txt` | `wildcard` |
| `/files/*path` | `/files/a/b.txt` | `path` |

The most specific route wins: a fixed path before a parameter, and a wildcard last. The order in which you add them does not matter.

```rust
use tsunagi::{Params, Tsunagi, model};

#[model]
struct Place {
    country: String,
    city: Option<String>,
}

let app = Tsunagi::new()
    // A single parameter can be taken as a plain value ...
    .get("/users/:id", |id: Params<u64>| format!("user {}", *id))
    // ... several need a struct.
    .get("/map/:country/:city?", |place: Params<Place>| place.0);
# app.build();
```

Two routes for the same method and path are a mistake, and the app does not start.

## Groups

`group` puts routes below a common prefix. Hooks added inside stay inside.

```rust
use tsunagi::Tsunagi;

let app = Tsunagi::new().group("/api", |app| {
    app.get("/", || "the root of the API")
        .group("/v1", |app| app.get("/status", || "fine"))
});
# app.build();
```

To move routes to another file, write a function that returns a `Tsunagi` and use it as a [plugin](./plugins).

## Options for a route

Every method has a variant ending in `_with`, for hooks, limits and documentation that belong to one route:

```rust
use tsunagi::Tsunagi;

let app = Tsunagi::new().post_with(
    "/notes",
    |text: tsunagi::Body<String>| text.0,
    |route| route.summary("Add a note").tag("notes").body_limit(10_000),
);
# app.build();
```
