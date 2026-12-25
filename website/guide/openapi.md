# OpenAPI

Add the plugin, and your API documents itself.

```rust
use tsunagi::{Body, OpenApi, Tsunagi, model};

/// Someone with an account.
#[model]
struct User {
    /// Shown to everyone.
    #[t(min_length = 3, example = "mio")]
    name: String,
}

let app = Tsunagi::new()
    .plugin(OpenApi::new("My API", "1.0.0").description("Everything about *eels*."))
    .post_with(
        "/users",
        |user: Body<User>| user.0,
        |route| route.summary("Create a user").tag("users"),
    );
# app.build();
```

- `/openapi` is an interactive page to read and try the API. It loads [Scalar](https://scalar.com) from a CDN.
- `/openapi/json` is the document itself, in version 3.1.

Paths, parameters, bodies, responses and constraints come from the types of your handlers. Doc comments become descriptions.

## Adding details

| Option of a route | Effect |
| --- | --- |
| `summary("…")` | a short title |
| `description("…")` | a longer text, in Markdown |
| `tag("…")` | groups routes |
| `deprecated()` | marks the route as outdated |
| `hide()` | leaves it out |

`OpenApi::path("/docs")` moves the page. To protect it, add the plugin after your authentication, or inside a `guard`.

::: tip
WebSockets cannot be described in OpenAPI. They are listed as a route that switches protocols, and the [client](./client) knows their messages.
:::
