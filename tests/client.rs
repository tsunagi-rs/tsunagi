//! The generated TypeScript client.

use std::process::Command;

use serde_json::Value;
use tsunagi::{
    Body, Bytes, Error, File, Headers, Params, Query, SignedCookies, StatusCode, Tsunagi,
    WebSocket, model, sse, status,
};

/// A user.
#[model]
#[serde(rename_all = "camelCase")]
struct User {
    /// Shown to everyone. Not the end: */
    user_name: String,
    age: Option<u8>,
    #[serde(default)]
    friends: Vec<User>,
}

#[model]
#[serde(tag = "type", rename_all = "lowercase")]
enum Shape {
    Circle { radius: f64 },
    Point,
}

#[model]
#[serde(rename_all = "lowercase")]
enum Mood {
    Good,
    Bad,
}

// Named like a global type on purpose.
#[model]
struct Record {
    title: String,
    file: File,
    more: Vec<File>,
}

#[model]
struct Search {
    q: String,
    tag: Vec<String>,
    limit: Option<u32>,
}

#[model]
#[serde(rename_all = "kebab-case")]
struct Token {
    x_token: String,
}

fn app() -> Tsunagi {
    Tsunagi::new()
        .cookie_secrets(["s".repeat(32)])
        .get("/", || "root")
        .get("/number", || 42)
        .get("/nothing", || StatusCode::NO_CONTENT)
        .group("/users", |app| {
            app.get("/:id", |id: Params<u32>| User {
                user_name: format!("user {}", *id),
                age: None,
                friends: vec![],
            })
            .post_with("/", |user: Body<User>| user.0, |r| r.summary("Adds a user").deprecated())
            .get("/:name/hello", |name: Params<String>| format!("Hello {}", *name))
            .get("/get", || "a segment called get")
        })
        .get("/search", |search: Query<Search>, token: Headers<Token>| {
            format!("{}: {} {:?} {:?}", token.x_token, search.q, search.tag, search.limit)
        })
        .post("/shape", |shape: Body<Shape>| shape.0)
        .post("/text", |text: Body<String>| text.0)
        .post("/bytes", |bytes: Bytes| bytes.len().to_string())
        .post("/upload", |upload: Body<Record>| {
            format!("{} {} {}", upload.title, upload.file.data.len(), upload.more.len())
        })
        .delete("/thing", || status(418, "teapot"))
        .get("/über uns/a.b", |_: SignedCookies| "about")
        .get("/events", || {
            sse(|events| async move {
                for n in 0..3 {
                    events.send(format!("{n}\n!")).await;
                }
            })
        })
        .ws("/echo/:id", |mut ws: WebSocket, id: Params<String>| async move {
            ws.send(id.0).await?;
            while let Some(message) = ws.recv().await? {
                ws.send(message).await?;
            }
            Ok::<_, Error>(())
        })
        .ws("/mood", |mut ws: WebSocket<Mood, Vec2>, _: Query<Value>| async move {
            while let Some(mood) = ws.recv().await? {
                ws.send(Vec2 { x: matches!(mood, Mood::Good).into(), y: 0 }).await?;
            }
            Ok::<_, Error>(())
        })
}

#[model]
struct Vec2 {
    x: u8,
    y: u8,
}

#[test]
fn generates_types() {
    let code = app().build().typescript();
    for expected in [
        "  /** A user. */\n  export type User = {\n    /** Shown to everyone. Not the end: * / */\n    userName: string\n    age?: (number | null)\n    friends?: Models.User[]\n  }\n",
        "  export type Mood = (\"good\" | \"bad\")\n",
        "    file: globalThis.Blob\n",
        "    (params: { id: number }): {\n      get: ((options?: RequestOptions) => Promise<Result<Models.User>>)\n    }\n",
        "\"über uns\": {",
        "subscribe: ((options?: {}) => Socket<Models.Mood, Models.Vec2>)",
        "[/^\\/echo\\/[^/]+$/, false, false],",
    ] {
        assert!(code.contains(expected), "missing {expected}\nin {code}");
    }
}

/// Type checks a program using the client and runs it against a real server.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs bun and downloads the TypeScript compiler"]
async fn works_with_typescript() {
    let app = app().build();
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("client");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("api.ts"), app.typescript()).unwrap();
    std::fs::write(dir.join("main.ts"), include_str!("client.ts")).unwrap();
    std::fs::write(dir.join("package.json"), r#"{ "type": "module" }"#).unwrap();

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(app.serve(listener, std::future::pending()));

    let run = |args: &[&str]| {
        let output = Command::new("bun").args(args).current_dir(&dir).env("API", &url).output();
        let output = output.expect("bun is installed");
        let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
        assert!(
            output.status.success(),
            "{args:?} failed:\n{}{}",
            text(&output.stdout),
            text(&output.stderr)
        );
    };
    run(&["main.ts"]);
    run(&[
        "x",
        "-p",
        "typescript@5.9",
        "tsc",
        "--noEmit",
        "--strict",
        "--target",
        "es2022",
        "--module",
        "esnext",
        "--moduleResolution",
        "bundler",
        "--lib",
        "es2022,dom,dom.iterable",
        "--noUncheckedIndexedAccess",
        "--exactOptionalPropertyTypes",
        "--isolatedModules",
        "main.ts",
    ]);
}
