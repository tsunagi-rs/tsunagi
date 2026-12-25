//! Uploads, signed cookies, tracing and reusable route options.

use std::{sync::Arc, sync::Mutex, time::Duration};

use serde_json::Value;
use tsunagi::{
    App, Body, Bytes, File, OpenApi, Request, RouteOptions, ServerTiming, SignedCookies, Stage,
    Trace, Tsunagi, model, status,
};

#[model]
struct Upload {
    title: String,
    count: u8,
    #[t(max_size = 4, content_type = "image/*")]
    picture: File,
    #[serde(default)]
    more: Vec<File>,
    extra: Option<File>,
}

fn part(headers: &str, body: &str) -> String {
    format!("--X\r\nContent-Disposition: form-data; {headers}\r\n\r\n{body}\r\n")
}

async fn upload(app: &App, parts: &[String]) -> (u16, String) {
    let request = Request::post("/")
        .header("content-type", "multipart/form-data; boundary=X")
        .body(format!("{}--X--\r\n", parts.concat()))
        .unwrap();
    let response = app.handle(request).await;
    (response.status().as_u16(), response.into_body().text().await.unwrap())
}

#[tokio::test]
async fn multipart() {
    let app = Tsunagi::new()
        .body_limit(10)
        .post_with(
            "/",
            |upload: Body<Upload>, raw: Bytes| {
                assert!(!raw.is_empty());
                assert!(upload.picture.data.is_empty() || &upload.picture.data[..] == b"png");
                upload.0
            },
            |route| route.body_limit(2000),
        )
        .plugin(OpenApi::new("x", "1"))
        .build();
    let png = |content: &str| {
        part("name=\"picture\"; filename=\"a.png\"\r\nContent-Type: image/png", content)
    };
    let title = part("name=\"title\"", "Tür");
    let count = part("name=\"count\"", "3");
    let more = part("name=\"more\"; filename=\"b\"", "1");
    // Browsers send this for an empty file input.
    let extra = part("name=\"extra\"; filename=\"\"", "");
    let (code, body) =
        upload(&app, &[title.clone(), count.clone(), png("png"), more.clone(), more, extra]).await;
    assert_eq!(code, 200, "{body}");
    let body: Value = serde_json::from_str(&body).unwrap();
    assert_eq!((&body["title"], &body["count"]), (&"Tür".into(), &3.into()));
    assert_eq!(body["picture"].to_string(), r#"{"name":"a.png","type":"image/png","size":3}"#);
    assert_eq!(body["more"].as_array().unwrap().len(), 2);
    assert!(body["extra"].is_null());

    let fails = async |parts: &[String], expected: &str| {
        let (code, body) = upload(&app, parts).await;
        assert!(code == 422 && body.contains(expected), "{code} {body}");
    };
    fails(&[title.clone(), count.clone(), png("large")], "at most 4 bytes").await;
    fails(&[title.clone(), count.clone()], r#""property":"/picture""#).await;
    let text = part("name=\"picture\"; filename=\"a.txt\"\r\nContent-Type: text/plain", "x");
    fails(&[title.clone(), count.clone(), text], "must be of type image/*").await;
    fails(&[title.clone(), count.clone(), part("name=\"picture\"", "x")], "expected a file").await;
    let file = part("name=\"title\"; filename=\"t\"", "x");
    fails(&[file, count.clone(), png("png")], "expected text, not a file").await;
    assert_eq!(upload(&app, &[png(&"x".repeat(2000))]).await.0, 413);

    // Unknown fields are ignored, whatever they are.
    let unknown = part("name=\"unknown\"; filename=\"f\"", "x");
    assert_eq!(upload(&app, &[title.clone(), count.clone(), png("png"), unknown]).await.0, 200);

    // A file cannot be smuggled in as JSON.
    for picture in [r#"["a","b",[1]]"#, r#"["a","b","c"]"#, r#""x""#, "{}"] {
        let body = format!(r#"{{"title":"a","count":1,"picture":{picture}}}"#);
        assert_eq!(app.handle(Request::post("/").body(body).unwrap()).await.status(), 422);
    }
    let broken = Request::post("/").header("content-type", "multipart/form-data").body("x");
    assert_eq!(app.handle(broken.unwrap()).await.status(), 400);

    let response = app.handle(Request::get("/openapi/json").body("").unwrap()).await;
    let document: Value = response.into_body().json().await.unwrap();
    let content = &document["paths"]["/"]["post"]["requestBody"]["content"];
    assert!(content["multipart/form-data"].is_object(), "{content}");
}

#[tokio::test]
async fn signed_cookies() {
    let build = |secrets: &[&str]| {
        Tsunagi::new()
            .cookie_secrets(secrets)
            .get("/set", |cookies: SignedCookies| cookies.set(("user", "me")))
            .get("/get", |cookies: SignedCookies| cookies.get("user").unwrap_or("none".into()))
            .build()
    };
    let (old, new) = ("o".repeat(32), "n".repeat(32));
    let app = build(&[&old]);
    let response = app.handle(Request::get("/set").body("").unwrap()).await;
    let cookie = response.headers()["set-cookie"].to_str().unwrap().to_owned();
    let cookie = cookie.strip_suffix("; Path=/").unwrap();

    let get = async |app: &App, cookie: &str| {
        let request = Request::get("/get").header("cookie", cookie).body("").unwrap();
        app.handle(request).await.into_body().text().await.unwrap()
    };
    assert_eq!(get(&app, cookie).await, "me");
    assert_eq!(get(&build(&[&new, &old]), cookie).await, "me");
    assert_eq!(get(&build(&[&new]), cookie).await, "none");
    assert_eq!(get(&app, "user=me").await, "none");
    assert_eq!(get(&app, &format!("{cookie}x")).await, "none");

    // A signed value is only good for the cookie it was signed for.
    let renamed = format!("theme={}", cookie.strip_prefix("user=").unwrap());
    let theme = Tsunagi::new()
        .cookie_secrets([&old])
        .get("/get", |cookies: SignedCookies| cookies.get("theme").unwrap_or("none".into()))
        .build();
    assert_eq!(get(&theme, &renamed).await, "none");

    let app = Tsunagi::new().get("/", |_: SignedCookies| ());
    assert!(app.try_build().is_err());
    // Runs for requests without a route.
    let app = Tsunagi::new().get("/", || ()).on_after_response(|_: SignedCookies| ());
    assert!(app.try_build().is_err());
}

#[tokio::test]
async fn tracing_stages() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    let app = Tsunagi::new()
        .plugin(ServerTiming)
        .on_after_response(move |trace: Trace| {
            *log.lock().unwrap() = trace.stages().to_vec();
        })
        .get("/", || async {
            tokio::time::sleep(Duration::from_millis(20)).await;
            "slow"
        })
        .build();
    let response = app.handle(Request::get("/").body("").unwrap()).await;
    let timing = response.headers()["server-timing"].to_str().unwrap();
    assert!(timing.contains("handle;dur=2") && timing.contains("total;dur="), "{timing}");
    drop(response);
    tokio::task::yield_now().await;
    let seen = seen.lock().unwrap();
    let handle = seen.iter().find(|(stage, _)| *stage == Stage::Handle).unwrap();
    assert!(handle.1 >= Duration::from_millis(20));
    assert_eq!(seen.last().unwrap().0, Stage::Send);
}

#[tokio::test]
async fn reusable_options() {
    fn role(name: &'static str) -> impl FnOnce(RouteOptions) -> RouteOptions {
        move |route| route.before_handle(move || (name != "admin").then(|| status(403, name)))
    }
    let app = Tsunagi::new()
        .get_with("/a", || "a", role("admin"))
        .get_with("/b", || "b", |route| route.with(role("admin")).with(role("user")))
        .build();
    for (path, code) in [("/a", 200), ("/b", 403)] {
        assert_eq!(app.handle(Request::get(path).body("").unwrap()).await.status(), code);
    }
}

#[tokio::test]
async fn failures_count_for_their_stage() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    let app = Tsunagi::new()
        .on_after_response(move |trace: Trace| {
            *log.lock().unwrap() = trace.stages().to_vec();
        })
        .get("/", || async {
            tokio::time::sleep(Duration::from_millis(20)).await;
            Err::<&str, _>(status(400, "no"))
        })
        .get("/panic", || -> &str { panic!("on purpose") })
        .build();
    drop(app.handle(Request::get("/").body("").unwrap()).await);
    tokio::task::yield_now().await;
    let took = |wanted| {
        let seen = seen.lock().unwrap();
        seen.iter().find(|(stage, _)| *stage == wanted).unwrap().1
    };
    assert!(took(Stage::Handle) >= Duration::from_millis(20));
    assert!(took(Stage::Error) < Duration::from_millis(20));
    assert_eq!(app.handle(Request::get("/panic").body("").unwrap()).await.status(), 500);
}

/// Models do not have to be usable in every place.
#[test]
fn limited_models() {
    #[model]
    struct Borrowed {
        name: &'static str,
    }
    #[model]
    struct NotSync {
        a: u8,
        #[serde(skip)]
        #[allow(dead_code)]
        cache: std::cell::Cell<u32>,
    }
    let app = Tsunagi::new()
        .get("/a", || Borrowed { name: "a" })
        .get("/b", || NotSync { a: 1, cache: Default::default() });
    app.build();
}
