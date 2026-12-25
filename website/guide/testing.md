# Testing

`build` gives you an app that answers requests directly, without a server or a port.

```rust
use tsunagi::{Body, Request, Tsunagi, model};

#[model]
struct User {
    #[t(min_length = 3)]
    name: String,
}

fn app() -> Tsunagi {
    Tsunagi::new().post("/users", |user: Body<User>| user.0)
}

# #[tokio::main(flavor = "current_thread")]
# async fn main() {
#     creates_users().await;
# }
# const IGNORE: &str = stringify! {
#[tokio::test]
# };
async fn creates_users() {
    let app = app().build();

    let request = Request::post("/users").body(r#"{ "name": "Mio" }"#).unwrap();
    let response = app.handle(request).await;
    assert_eq!(response.status(), 200);
    let user: User = response.into_body().json().await.unwrap();
    assert_eq!(user.name, "Mio");

    let request = Request::post("/users").body(r#"{ "name": "x" }"#).unwrap();
    assert_eq!(app.handle(request).await.status(), 422);
}
```

The body of a response can be read with `text()`, `json()` or `bytes()`.

Put your routes into a function returning a `Tsunagi`, as above, and use it both in `main` and in tests. To replace a database or a clock, give that function a parameter.

## Does it start?

`build` panics if the app is inconsistent, for example because state is missing. The simplest useful test is therefore:

```rust
# fn app() -> tsunagi::Tsunagi { tsunagi::Tsunagi::new() }
#[test]
fn app_is_consistent() {
    app().build();
}
# app_is_consistent_too();
# fn app_is_consistent_too() { app().build(); }
```

`try_build` returns all problems as an error instead.

## With a server

WebSockets need a real connection. Use port 0 to get a free one:

```rust
use tokio::net::TcpListener;
use tsunagi::Tsunagi;

# #[tokio::main(flavor = "current_thread")]
# async fn main() -> std::io::Result<()> {
let app = Tsunagi::new().get("/", || "Hello").build();
let listener = TcpListener::bind("127.0.0.1:0").await?;
let address = listener.local_addr()?;
tokio::spawn(app.serve(listener, std::future::pending()));
// Connect to `address` with the client of your choice.
# let _ = address;
# Ok(())
# }
```
