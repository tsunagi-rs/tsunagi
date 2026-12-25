//! Run with `cargo run --example users`, then open http://127.0.0.1:3000/openapi

use std::sync::{
    Mutex,
    atomic::{AtomicU64, Ordering},
};

use tsunagi::{
    Body, Cors, Derived, HeaderMap, OpenApi, Params, Query, Set, State, Status, Tsunagi, model,
    status,
};

#[model]
#[derive(Clone)]
struct User {
    id: u64,
    name: String,
}

#[model]
struct NewUser {
    /// Shown to everyone.
    #[t(min_length = 3, max_length = 32)]
    name: String,
    #[t(format = "email")]
    email: Option<String>,
}

#[model]
struct Search {
    /// Only users whose name contains this.
    name: Option<String>,
}

#[derive(Default)]
struct Users {
    next: AtomicU64,
    all: Mutex<Vec<User>>,
}

#[derive(Clone)]
struct Session {
    name: String,
}

/// A plugin is just another instance. `as_scoped` hands its hooks to whoever
/// uses it.
fn auth() -> Tsunagi {
    Tsunagi::named("auth")
        .resolve(|headers: HeaderMap| {
            let token = headers.get("authorization").and_then(|value| value.to_str().ok());
            match token.and_then(|token| token.strip_prefix("Bearer ")) {
                Some(name) => Ok(Session { name: name.to_owned() }),
                None => Err(status(401, "log in first")),
            }
        })
        .as_scoped()
}

fn users() -> Tsunagi {
    Tsunagi::new()
        .get("/", |search: Query<Search>, users: State<Users>| {
            let wanted = search.name.as_deref().unwrap_or_default();
            let all = users.all.lock().unwrap();
            all.iter().filter(|user| user.name.contains(wanted)).cloned().collect::<Vec<_>>()
        })
        .get("/:id", |id: Params<u64>, users: State<Users>| find(&users, *id))
        .guard(|app| {
            app.plugin(auth()).post_with(
                "/",
                |new: Body<NewUser>, me: Derived<Session>, users: State<Users>, set: Set| {
                    let user =
                        User { id: users.next.fetch_add(1, Ordering::Relaxed), name: new.0.name };
                    tracing::info!("{} created {}", me.name, user.name);
                    users.all.lock().unwrap().push(user.clone());
                    set.status(201);
                    user
                },
                |route| route.summary("Create a user").tag("users"),
            )
        })
}

fn find(users: &Users, id: u64) -> Result<User, Status<&'static str>> {
    let all = users.all.lock().unwrap();
    all.iter().find(|user| user.id == id).cloned().ok_or(status(404, "no such user"))
}

#[tokio::main]
async fn main() -> std::io::Result<()> {
    tracing_subscriber::fmt().init();
    Tsunagi::new()
        .plugin(Cors::any())
        .plugin(OpenApi::new("Users", "1.0.0"))
        .state(Users::default())
        .get("/", || "Hello tsunagi")
        .group("/users", |app| app.plugin(users()))
        .listen("127.0.0.1:3000")
        .await
}
