# Getting started

tsunagi is a web framework for Rust, modelled after [ElysiaJS](https://elysiajs.com). You describe your data once, as a struct. From that you get parsing, validation, JSON, OpenAPI documentation and a typed client for your frontend.

## Install

You need Rust 1.88 or newer.

```sh
cargo new my-api && cd my-api
cargo add tsunagi-web
cargo add tokio --features full
```

The package is called `tsunagi-web`. In code it is just `tsunagi`.

## Your first app

Put this into `src/main.rs`:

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
        .post("/users", |user: Body<User>| user.0)
        .listen("127.0.0.1:3000")
        .await
}
```

Start it with `cargo run` and try it:

```sh
curl localhost:3000/double/21
curl localhost:3000/users --json '{ "name": "Mio", "age": 20 }'
curl localhost:3000/users --json '{ "name": "al", "age": 7 }'
```

The last one is answered with status 422 and a list of everything that is wrong with it. Open <http://localhost:3000/openapi> to see the documentation of your API.

## How to read it

- **Routes** connect a method and a path with a handler.
- **Handlers** are functions, sync or async. Their arguments say what they need: `Body<User>` is the parsed and validated body, `Params<u32>` a number from the path.
- **Models** are structs marked with `#[model]`. They can be received, sent and documented.
- **Plugins** add things to an app, here the documentation.

If something does not fit together, the app does not start. A handler asking for state nobody registered, or `Params` that do not match the path, is reported right away and not with the first request.

## Where to go next

- [Routing](./routing) for paths, methods and groups
- [Models](./models) for everything `#[model]` can do
- [Lifecycle](./lifecycle) for hooks such as authentication
- [Coming from Elysia](./from-elysia) if you know the original

Complete programs are in the [examples folder](https://github.com/tsunagi-rs/tsunagi/tree/main/examples): a user API with login, and a chat.
