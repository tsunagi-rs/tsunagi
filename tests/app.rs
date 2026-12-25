use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU64, Ordering},
};

use serde_json::{Value, json};
use tsunagi::{
    App, Body, Cookies, Cors, Derived, Error, ErrorCode, HeaderMap, Headers, Html, Method, OpenApi,
    Params, Query, Request, Response, ResponseBody, Set, State, Tsunagi, model, redirect, status,
};

async fn send(app: &App, method: &str, path: &str, body: &str) -> (u16, String) {
    let request = Request::builder().method(method).uri(path).body(body.to_owned()).unwrap();
    let response = app.handle(request).await;
    (response.status().as_u16(), response.into_body().text().await.unwrap())
}

async fn get(app: &App, path: &str) -> (u16, String) {
    send(app, "GET", path, "").await
}

fn ok(text: &str) -> (u16, String) {
    (200, text.to_owned())
}

#[model]
#[derive(Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
struct User {
    /// Shown to everyone.
    #[t(min_length = 3, max_length = 10, pattern = "^[a-z]+$")]
    user_name: String,
    #[t(format = "email")]
    email: Option<String>,
    #[t(minimum = 18, maximum = 150)]
    age: u8,
    #[serde(default)]
    #[t(max_items = 2)]
    tags: Vec<Tag>,
}

#[model]
#[derive(Debug, Clone, PartialEq)]
struct Tag(#[t(min_length = 1)] String);

#[model]
#[serde(tag = "type", rename_all = "snake_case")]
enum Shape {
    Circle {
        #[t(minimum = 0)]
        radius: f64,
    },
    Empty,
}

#[model]
#[derive(Debug, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Sort {
    Asc,
    Desc,
}

#[model]
struct Page<T> {
    items: Vec<T>,
}

#[tokio::test]
async fn returns() {
    async fn named() -> &'static str {
        "named"
    }
    let app = Tsunagi::new()
        .get("/sync", || "sync")
        .get("/async", || async { "async" })
        .get("/fn", named)
        .get("/number", || 42)
        .get("/json", || json!({ "a": 1 }))
        .get("/html", || Html("<p>"))
        .get("/status", || status(201, "made"))
        .get("/redirect", || redirect("/sync"))
        .get("/result", || -> Result<&str, Error> { Err(status(418, "tea"))? })
        .get("/page", || Page { items: vec![Tag("x".into())] })
        .build();
    assert_eq!(get(&app, "/sync").await, ok("sync"));
    assert_eq!(get(&app, "/async").await, ok("async"));
    assert_eq!(get(&app, "/fn").await, ok("named"));
    assert_eq!(get(&app, "/number").await, ok("42"));
    assert_eq!(get(&app, "/json").await, ok(r#"{"a":1}"#));
    assert_eq!(get(&app, "/html").await, ok("<p>"));
    assert_eq!(get(&app, "/status").await, (201, "made".into()));
    assert_eq!(get(&app, "/redirect").await, (302, String::new()));
    assert_eq!(get(&app, "/result").await, (418, "tea".into()));
    assert_eq!(get(&app, "/page").await, ok(r#"{"items":["x"]}"#));
}

#[tokio::test]
async fn routing() {
    let app = Tsunagi::new()
        .get("/", || "root")
        .get("/a/:id", |id: Params<u64>| (*id + 1).to_string())
        .post("/a/new", || "new")
        .get("/a/:name/b", |name: Params<String>| name.0)
        .get("/opt/:x?", |x: Params<Option<String>>| x.0.unwrap_or("none".into()))
        .get("/files/*", |rest: Params<String>| rest.0)
        .all("/any", |method: Method| method.to_string())
        .group("/api", |app| app.get("/", || "api").get("/{x}", || "braces"))
        .build();
    assert_eq!(get(&app, "/").await, ok("root"));
    assert_eq!(get(&app, "/a/1").await, ok("2"));
    assert_eq!(get(&app, "/a/1/?q").await, ok("2"));
    assert_eq!(get(&app, "/a/new").await.0, 422);
    assert_eq!(get(&app, "/a/J%C3%BCrgen/b").await, ok("Jürgen"));
    assert_eq!(get(&app, "/a/%FF/b").await.0, 400);
    assert_eq!(get(&app, "/opt").await, ok("none"));
    assert_eq!(get(&app, "/opt/y").await, ok("y"));
    assert_eq!(get(&app, "/files/a/b/").await, ok("a/b/"));
    assert_eq!(send(&app, "PURGE", "/any", "").await, ok("PURGE"));
    assert_eq!(get(&app, "/api").await, ok("api"));
    assert_eq!(get(&app, "/api/{x}").await, ok("braces"));
    assert_eq!(get(&app, "/nope").await, (404, "NOT_FOUND".into()));
    assert_eq!(send(&app, "POST", "/", "").await.0, 404);

    let head = app.handle(Request::head("/").body("").unwrap()).await;
    assert_eq!(head.headers()["content-length"], "4");
    assert_eq!(head.into_body().text().await.unwrap(), "");
}

#[tokio::test]
async fn body_validation() {
    let app = Tsunagi::new()
        .post("/", |user: Body<User>| user.0)
        .post("/shape", |shape: Body<Shape>| shape.0)
        .post("/maybe", |n: Body<Option<u8>>| n.0.unwrap_or(0))
        .body_limit(200)
        .build();
    let valid = r#"{"userName":"alice","email":null,"age":20,"tags":["x"]}"#;
    assert_eq!(send(&app, "POST", "/", valid).await, ok(valid));

    let bad = r#"{"userName":"A","email":"x","age":3,"tags":["","b","c"]}"#;
    let (code, body) = send(&app, "POST", "/", bad).await;
    let body: Value = serde_json::from_str(&body).unwrap();
    assert_eq!((code, &body["on"], &body["type"]), (422, &json!("body"), &json!("validation")));
    let errors = body["errors"].as_array().unwrap();
    let paths: Vec<_> = errors.iter().map(|e| e["path"].as_str().unwrap()).collect();
    assert_eq!(paths, ["/userName", "/userName", "/email", "/age", "/tags", "/tags/0"]);

    let (code, body) = send(&app, "POST", "/", r#"{"userName":"alice"}"#).await;
    assert_eq!(code, 422);
    assert!(body.contains(r#"{"message":"is required","path":"/age"}"#), "{body}");
    let (_, body) = send(&app, "POST", "/", r#"{"userName":"alice","age":"x"}"#).await;
    assert!(body.contains(r#""property":"/age""#), "{body}");

    assert_eq!(send(&app, "POST", "/", "{").await.0, 400);
    assert_eq!(send(&app, "POST", "/", &format!("{valid}x")).await.0, 400);
    assert_eq!(send(&app, "POST", "/", &" ".repeat(201)).await.0, 413);
    assert_eq!(send(&app, "POST", "/maybe", "").await, ok("0"));
    assert_eq!(send(&app, "POST", "/maybe", "7").await, ok("7"));

    assert_eq!(send(&app, "POST", "/shape", r#"{"type":"empty"}"#).await.0, 200);
    let (code, body) = send(&app, "POST", "/shape", r#"{"type":"circle","radius":-1}"#).await;
    assert_eq!(code, 422);
    assert!(body.contains(r#""property":"/radius""#), "{body}");

    let form = |kind: &str, body: &'static str| {
        Request::post("/").header("content-type", kind).body(body).unwrap()
    };
    let form_type = "application/x-www-form-urlencoded; charset=utf-8";
    let response = app.handle(form(form_type, "userName=bob&age=20&tags=a&tags=b")).await;
    let body: Value = response.into_body().json().await.unwrap();
    assert_eq!(body["tags"], json!(["a", "b"]));
    assert_eq!(app.handle(form("image/png", "")).await.status(), 415);
}

#[tokio::test]
async fn query_and_headers() {
    #[model]
    struct Filter {
        #[t(maximum = 100)]
        limit: Option<u32>,
        sort: Option<Sort>,
        #[serde(default)]
        id: Vec<i64>,
        #[serde(default)]
        deep: bool,
    }
    #[model]
    #[serde(rename_all = "kebab-case")]
    struct Auth {
        x_api_key: String,
    }
    let app = Tsunagi::new()
        .get("/", |q: Query<Filter>| q.0)
        .get("/key", |h: Headers<Auth>| h.0.x_api_key)
        .build();
    let (_, body) = get(&app, "/?limit=5&id=1&id=-2&sort=desc&deep=true&other=1").await;
    assert_eq!(body, r#"{"limit":5,"sort":"desc","id":[1,-2],"deep":true}"#);
    assert_eq!(get(&app, "/").await.1, r#"{"limit":null,"sort":null,"id":[],"deep":false}"#);
    for bad in ["limit=101", "limit=x", "sort=up", "id=1&id=y"] {
        assert_eq!(get(&app, &format!("/?{bad}")).await.0, 422, "{bad}");
    }
    assert_eq!(get(&app, "/key").await.0, 422);
    let request = Request::get("/key").header("X-Api-Key", "k").body("").unwrap();
    assert_eq!(app.handle(request).await.into_body().text().await.unwrap(), "k");
}

type Log = Arc<Mutex<Vec<&'static str>>>;

#[tokio::test]
async fn lifecycle_order() {
    let log = Log::default();
    let note = |text| {
        let log = log.clone();
        move || log.lock().unwrap().push(text)
    };
    let app = Tsunagi::new()
        .on_after_response(note("response"))
        .on_after_handle(note("after"))
        .on_before_handle(note("before"))
        .on_transform(note("transform"))
        .on_request(note("request"))
        .post_with(
            "/",
            {
                let note = note("handler");
                move |_: Body<u8>| note()
            },
            |route| route.before_handle(note("own before")),
        )
        .on_before_handle(note("too late"))
        .build();
    let take = || std::mem::take(&mut *log.lock().unwrap());

    assert_eq!(send(&app, "POST", "/", "1").await.0, 200);
    tokio::task::yield_now().await;
    assert_eq!(
        take(),
        ["request", "transform", "before", "own before", "handler", "after", "response"]
    );
    // Invalid input never reaches `before_handle`.
    assert_eq!(send(&app, "POST", "/", "x").await.0, 400);
    tokio::task::yield_now().await;
    assert_eq!(take(), ["request", "transform", "response"]);
}

#[tokio::test]
async fn derive_resolve_and_state() {
    #[derive(Clone)]
    struct Token(Option<String>);
    #[derive(Clone)]
    struct Admin(String);

    let app = Tsunagi::new()
        .state(AtomicU64::new(0))
        .derive(|headers: HeaderMap| {
            Token(headers.get("authorization").and_then(|v| Some(v.to_str().ok()?.to_owned())))
        })
        .on_before_handle(|hits: State<AtomicU64>| {
            hits.fetch_add(1, Ordering::Relaxed);
        })
        .get("/public", |hits: State<AtomicU64>| hits.load(Ordering::Relaxed))
        .guard(|app| {
            app.resolve(|token: Derived<Token>| async move {
                match token.0.0 {
                    Some(name) => Ok(Admin(name)),
                    None => Err(status(401, "who are you?")),
                }
            })
            .get("/private", |admin: Derived<Admin>| admin.0.0)
        });
    let app = app.build();
    assert_eq!(get(&app, "/private").await, (401, "who are you?".into()));
    assert_eq!(get(&app, "/public").await, ok("2"));
    let request = Request::get("/private").header("authorization", "root").body("").unwrap();
    assert_eq!(app.handle(request).await.into_body().text().await.unwrap(), "root");
}

#[tokio::test]
async fn short_circuit_and_response_hooks() {
    let app = Tsunagi::new()
        .on_after_handle(|set: Set| {
            set.header("x-after", "1");
        })
        .map_response(|response: Response| async move {
            let text = response.into_body().text().await.unwrap();
            text.to_uppercase()
        })
        .get_with(
            "/",
            || "handler",
            |r| {
                r.before_handle(|q: Query<std::collections::HashMap<String, String>>| {
                    q.contains_key("stop").then_some("stopped")
                })
            },
        )
        .build();
    assert_eq!(get(&app, "/").await, ok("HANDLER"));
    assert_eq!(get(&app, "/?stop").await, ok("STOPPED"));
    let response = app.handle(Request::get("/?stop").body("").unwrap()).await;
    assert_eq!(response.headers()["x-after"], "1");
}

#[tokio::test]
async fn errors() {
    let app = Tsunagi::new()
        .on_error(|err: Error| match err.code() {
            ErrorCode::NotFound => Some(status(404, "lost")),
            _ if err.downcast_ref::<std::num::ParseIntError>().is_some() => {
                Some(status(400, "not a number"))
            }
            _ => None,
        })
        .get("/parse", || "x".parse::<u8>().map(|n| n.to_string()))
        .get("/io", || -> std::io::Result<()> { Err(std::io::Error::other("secret")) })
        .get("/header", |set: Set| {
            set.header("x", "a\nb");
        })
        .build();
    assert_eq!(get(&app, "/nope").await, (404, "lost".into()));
    assert_eq!(get(&app, "/parse").await, (400, "not a number".into()));
    assert_eq!(get(&app, "/io").await, (500, "INTERNAL_SERVER_ERROR".into()));
    assert_eq!(get(&app, "/header").await.0, 500);

    let app = Tsunagi::new().on_error(|_: Error| Some("oops")).build();
    assert_eq!(get(&app, "/").await, (404, "oops".into()));
}

#[tokio::test]
async fn hook_scopes() {
    let plugin = |app: Tsunagi| app.get("/plugin", || "ok");
    let block = |app: Tsunagi| app.on_before_handle(|| Some("blocked"));

    // Local hooks stay inside, but reach the instances used afterwards.
    let app = Tsunagi::new()
        .plugin(Tsunagi::new().plugin(block).plugin(Tsunagi::new().plugin(plugin)))
        .get("/", || "ok")
        .build();
    assert_eq!(get(&app, "/").await, ok("ok"));
    assert_eq!(get(&app, "/plugin").await, ok("blocked"));

    // Scoped hooks reach one level up, global ones all.
    let nest = |inner: Tsunagi| {
        let parent = Tsunagi::new().plugin(inner).get("/parent", || "ok");
        Tsunagi::new().get("/early", || "ok").plugin(parent).get("/main", || "ok").build()
    };
    let scoped = nest(Tsunagi::new().plugin(block).as_scoped());
    assert_eq!(get(&scoped, "/parent").await, ok("blocked"));
    assert_eq!(get(&scoped, "/main").await, ok("ok"));
    let global = nest(Tsunagi::new().plugin(block).as_global());
    assert_eq!(get(&global, "/parent").await, ok("blocked"));
    assert_eq!(get(&global, "/main").await, ok("blocked"));
    assert_eq!(get(&global, "/early").await, ok("ok"));
}

#[tokio::test]
async fn named_plugins_run_once() {
    let count = Arc::new(AtomicU64::new(0));
    let counter = || {
        let count = count.clone();
        Tsunagi::named_with("counter", "")
            .on_before_handle(move || {
                count.fetch_add(1, Ordering::Relaxed);
            })
            .get("/count", || "count")
            .as_global()
    };
    let app = Tsunagi::new()
        .plugin(counter())
        .plugin(counter())
        .plugin(
            Tsunagi::new()
                .plugin(|app: Tsunagi| app.group("/b", |b| b.plugin(counter()).get("/", || "b"))),
        )
        .build();
    assert_eq!(get(&app, "/b").await, ok("b"));
    assert_eq!(count.load(Ordering::Relaxed), 1);
    assert_eq!(get(&app, "/count").await, ok("count"));
    assert_eq!(count.load(Ordering::Relaxed), 2);
}

#[tokio::test]
async fn cookies() {
    let app = Tsunagi::new()
        .get("/", |cookies: Cookies, set: Set| {
            let seen = cookies.get("a").unwrap_or_default();
            cookies.set(("b", "x y"));
            cookies.remove("a");
            set.status(202);
            seen
        })
        .build();
    let request = Request::get("/").header("cookie", "a=1%202; c=3").body("").unwrap();
    let response = app.handle(request).await;
    assert_eq!(response.status(), 202);
    let mut set: Vec<_> = response.headers().get_all("set-cookie").iter().collect();
    set.sort();
    assert!(set[0].to_str().unwrap().starts_with("a=; "), "{set:?}");
    assert_eq!(set[1], "b=x%20y; Path=/");
    assert_eq!(response.into_body().text().await.unwrap(), "1 2");
}

#[tokio::test]
async fn build_reports_mistakes() {
    let app = Tsunagi::new()
        .on_request(|_: Body<String>| ())
        .get("/a", |_: State<u8>| ())
        .get("/b", |_: Derived<u8>| ())
        .get("/c/:x", |_: Params<Tag>| ())
        .get("/d", |_: Params<Tag>| ())
        .get("/e/:id", || ())
        .get("/e/:other", || ())
        .get("/f/*/g", || ())
        .get("/g", |_: Response| ())
        .get_with(
            "/h",
            || (),
            |r| r.resolve(|| Ok::<_, Error>(1u8)).after_handle(|_: Derived<u8>| ()),
        );
    let message = app.try_build().err().unwrap().to_string();
    let lines: Vec<_> = message.lines().skip(1).collect();
    assert_eq!(lines.len(), 8, "{message}");
    assert!(!message.contains("/c/"), "{message}");
}

#[tokio::test]
async fn openapi() {
    #[model]
    struct Tree {
        children: Vec<Tree>,
    }
    let app = Tsunagi::new()
        .post_with(
            "/users/:id",
            |_: Params<u64>, user: Body<User>| user.0,
            |r| r.summary("Update").tag("users"),
        )
        .get("/tree", || Tree { children: vec![] })
        .group("/v1", |app| app.plugin(OpenApi::new("Test", "1")))
        .build();
    let (_, body) = get(&app, "/v1/openapi/json").await;
    let doc: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(doc["paths"].as_object().unwrap().len(), 2);
    let op = &doc["paths"]["/users/{id}"]["post"];
    assert_eq!(op["summary"], "Update");
    assert_eq!(op["parameters"][0]["name"], "id");
    let reference = json!({ "$ref": "#/components/schemas/User" });
    assert_eq!(op["requestBody"]["content"]["application/json"]["schema"], reference);
    assert_eq!(op["responses"]["200"]["content"]["application/json"]["schema"], reference);
    let user = &doc["components"]["schemas"]["User"];
    assert_eq!(user["required"], json!(["userName", "age"]));
    assert_eq!(user["properties"]["userName"]["minLength"], 3);
    assert_eq!(user["properties"]["userName"]["description"], "Shown to everyone.");
    assert!(get(&app, "/v1/openapi").await.1.contains(r#"data-url="openapi/json""#));
}

#[tokio::test]
async fn cors() {
    let app = Tsunagi::new()
        .plugin(Cors::origins(["https://a.example"]).credentials())
        .get("/", || "x")
        .build();
    let from = |method: &str, origin: &str| {
        Request::builder()
            .method(method)
            .uri("/")
            .header("origin", origin)
            .header("access-control-request-method", "GET")
            .body("")
            .unwrap()
    };
    let allowed = "access-control-allow-origin";
    let response = app.handle(from("OPTIONS", "https://a.example")).await;
    assert_eq!(response.status(), 204);
    assert_eq!(response.headers()[allowed], "https://a.example");
    let response = app.handle(from("GET", "https://evil.example")).await;
    assert!(!response.headers().contains_key(allowed));
    assert_eq!(response.headers()["vary"], "origin");
}

#[tokio::test]
async fn named_plugins_with_settings() {
    // Neither variant may drop the stricter check.
    let plain = |role: &'static str| {
        Tsunagi::named("role")
            .on_before_handle(move || (role == "admin").then_some(role))
            .as_scoped()
    };
    let seeded = |role: &'static str| {
        Tsunagi::named_with("role", role)
            .on_before_handle(move || (role == "admin").then_some(role))
            .as_scoped()
    };
    for role in [&plain as &dyn Fn(_) -> Tsunagi, &seeded] {
        let app = Tsunagi::new()
            .plugin(role("user"))
            .guard(|app| app.plugin(role("admin")).get("/", || "open"))
            .build();
        assert_eq!(get(&app, "/").await, ok("admin"));
    }
}

#[tokio::test]
async fn overlapping_routes() {
    let app = Tsunagi::new()
        .get("/users", || "users")
        .get("/users/:id", |id: Params<String>| id.0)
        .get("/users/*", || "deep")
        .get("/*", || "fallback")
        .all("/any", || "any")
        .get("/d/:a?/:b?", |p: Params<std::collections::BTreeMap<String, String>>| p.0)
        .get("/über uns", || "about")
        .build();
    assert_eq!(get(&app, "/users/").await, ok("users"));
    assert_eq!(get(&app, "/users/1").await, ok("1"));
    assert_eq!(get(&app, "/users/a%2Fb%25").await, ok("a/b%"));
    assert_eq!(get(&app, "/users/1/x").await, ok("deep"));
    assert_eq!(get(&app, "/x").await, ok("fallback"));
    assert_eq!(get(&app, "/any").await, ok("any"));
    assert_eq!(get(&app, "/d").await, ok("{}"));
    assert_eq!(get(&app, "/d/1/2").await, ok(r#"{"a":"1","b":"2"}"#));
    assert_eq!(get(&app, "/%C3%BCber%20uns").await, ok("about"));
}

#[tokio::test]
async fn responses_without_content() {
    let app = Tsunagi::new()
        .get("/", || status(204, "ignored"))
        .get("/set", |set: Set| {
            set.status(204);
            "ignored"
        })
        .build();
    for (method, path) in [("GET", "/"), ("HEAD", "/"), ("GET", "/set")] {
        let request = Request::builder().method(method).uri(path).body("").unwrap();
        let response = app.handle(request).await;
        assert_eq!(response.status(), 204);
        assert!(!response.headers().contains_key("content-length"));
        assert_eq!(response.into_body().text().await.unwrap(), "");
    }
}

#[tokio::test]
async fn schema_matches_serde() {
    #[model]
    struct Numbers {
        #[t(maximum = 9007199254740992)]
        big: u64,
        #[t(minimum = -1.5)]
        float: f32,
    }
    #[model]
    struct Limit {
        #[t(maximum = 100)]
        limit: Option<u8>,
        #[serde(skip_serializing_if = "Vec::is_empty", default)]
        list: Vec<u8>,
    }
    #[model]
    #[allow(non_camel_case_types)]
    enum Raw {
        r#type,
        Other,
    }
    let app = Tsunagi::new()
        .get("/", |q: Query<Numbers>| q.0)
        .get("/a/:id", |_: Query<Option<Limit>>, _: Params<u8>| Raw::r#type)
        .post("/a/:name", |_: Params<String>| ())
        .plugin(OpenApi::new("<T>", "1"))
        .build();
    assert_eq!(get(&app, "/?big=9007199254740992&float=-1.5").await.0, 200);
    assert_eq!(get(&app, "/?big=9007199254740993&float=1").await.0, 422);
    assert_eq!(get(&app, "/?big=1&float=NaN").await.0, 422);
    assert_eq!(get(&app, "/a/1").await, ok(r#""type""#));

    let doc: Value = serde_json::from_str(&get(&app, "/openapi/json").await.1).unwrap();
    let item = &doc["paths"]["/a/{id}"];
    assert_eq!(item["post"]["parameters"][0]["name"], "id");
    let limit = &item["get"]["parameters"][0];
    assert_eq!((&limit["name"], &limit["schema"]["maximum"]), (&json!("limit"), &json!(100)));
    assert_eq!(doc["components"]["schemas"]["Raw"]["enum"], json!(["type", "Other"]));
    assert!(get(&app, "/openapi/").await.1.contains(r#"data-url="json""#));

    let tagged = Tsunagi::new().get("/", |_: Query<Shape>| ());
    assert!(tagged.try_build().is_err());
}

#[tokio::test]
async fn many_keys_are_cheap() {
    let app = Tsunagi::new().post("/", |_: Body<Value>| ()).build();
    let body: String = (0..50_000).map(|n| format!("{n}&")).collect();
    let request = Request::post("/")
        .header("content-type", "application/x-www-form-urlencoded")
        .body(body)
        .unwrap();
    let start = std::time::Instant::now();
    assert_eq!(app.handle(request).await.status(), 200);
    assert!(start.elapsed().as_secs() < 10);
}

#[tokio::test(start_paused = true)]
async fn shutdown_waits_but_not_forever() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let finished = Arc::new(AtomicU64::new(0));
    let count = finished.clone();
    let app = Tsunagi::new()
        .on_after_response(move || {
            let count = count.clone();
            async move {
                tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                count.fetch_add(1, Ordering::Relaxed);
            }
        })
        .get("/", || "x")
        .build();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    let client = async {
        stream.write_all(b"GET / HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n").await.unwrap();
        let mut out = String::new();
        stream.read_to_string(&mut out).await.unwrap();
        // Another client never finishes its request.
        stream = tokio::net::TcpStream::connect(addr).await.unwrap();
        stream.write_all(b"GET / HT").await.unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    };
    app.serve(listener, client).await.unwrap();
    assert_eq!(finished.load(Ordering::Relaxed), 1);
}

#[tokio::test]
async fn over_the_network() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let (done, finished) = tokio::sync::oneshot::channel::<()>();
    let done = Mutex::new(Some(done));
    let app = Tsunagi::new()
        .post("/", |text: Body<String>| text.0)
        .get("/stream", || {
            let chunks = ["a", "b"].map(|c| Ok::<_, std::io::Error>(c.into()));
            Response::new(ResponseBody::stream(futures_util::stream::iter(chunks)))
        })
        .on_after_response(move || {
            drop(done.lock().unwrap().take());
        })
        .get("/last", || "bye")
        .build();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let server = tokio::spawn(app.serve(listener, async { stopped.await.unwrap() }));

    let exchange = async |request: &str| {
        let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut out = String::new();
        stream.read_to_string(&mut out).await.unwrap();
        out
    };
    let head = "Host: x\r\nConnection: close\r\nContent-Type: text/plain\r\n";
    let reply = exchange(&format!("POST / HTTP/1.1\r\n{head}Content-Length: 2\r\n\r\nhi")).await;
    assert!(reply.starts_with("HTTP/1.1 200 OK") && reply.ends_with("\r\n\r\nhi"), "{reply}");
    let reply = exchange(&format!("GET /stream HTTP/1.1\r\n{head}\r\n")).await;
    assert!(
        reply.contains("transfer-encoding: chunked") && reply.contains("a\r\n1\r\nb"),
        "{reply}"
    );
    let reply = exchange(&format!("GET /last HTTP/1.1\r\n{head}\r\n")).await;
    assert!(reply.ends_with("bye"));
    assert!(finished.await.is_err(), "the hook drops the sender");
    stop.send(()).unwrap();
    server.await.unwrap().unwrap();
}
