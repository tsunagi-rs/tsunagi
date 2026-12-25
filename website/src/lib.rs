//! Checks the website: every example in the guide has to compile and run, and
//! what the front page shows has to be what tsunagi really answers.

macro_rules! pages {
    ($($name:ident $path:literal,)*) => {$(
        #[cfg(doctest)]
        #[doc = include_str!(concat!("../guide/", $path, ".md"))]
        struct $name;
    )*

        /// The pages with checked examples.
        pub const PAGES: &[&str] = &[$($path),*];
    };
}

#[cfg(doctest)]
#[doc = include_str!("../index.md")]
struct FrontPage;

pages! {
    GettingStarted "getting-started",
    Routing "routing",
    Models "models",
    Input "input",
    Responses "responses",
    Lifecycle "lifecycle",
    Plugins "plugins",
    Errors "errors",
    Cookies "cookies",
    Uploads "uploads",
    WebSockets "websockets",
    Events "events",
    OpenApi "openapi",
    Client "client",
    Testing "testing",
    Deployment "deployment",
    FromElysia "from-elysia",
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};
    use tsunagi::{Body, Derived, OpenApi, Params, Request, State, Tsunagi, model};

    #[model]
    struct User {
        #[t(min_length = 3)]
        name: String,
        #[t(minimum = 18)]
        age: u8,
    }

    /// Set `UPDATE=1` to write the file instead of comparing it.
    #[tokio::test]
    async fn front_page_is_real() {
        let app = Tsunagi::new()
            .post("/users", |user: Body<User>| user.0)
            .plugin(OpenApi::new("Demo", "1"))
            .build();
        let bad = Request::post("/users").body(r#"{ "name": "al", "age": 7 }"#).unwrap();
        let response: Value = app.handle(bad).await.into_body().json().await.unwrap();
        let docs = Request::get("/openapi/json").body("").unwrap();
        let docs: Value = app.handle(docs).await.into_body().json().await.unwrap();
        let code = app.typescript();
        let start = code.find("  export type User").unwrap();
        let end = start + code[start..].find("\n  }").unwrap() + 4;

        let broken = Tsunagi::new()
            .get("/hits", |_: State<u64>| "")
            .get("/me", |_: Derived<u32>| "")
            .get("/users/:id", |_: Params<User>| "");
        let demo = json!({
            "response": response["errors"],
            "schema": docs["components"]["schemas"]["User"]["properties"],
            "client": code[start..end],
            "mistakes": broken.try_build().err().unwrap().to_string(),
        });

        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/.vitepress/theme/demo.json");
        let text = serde_json::to_string_pretty(&demo).unwrap() + "\n";
        if std::env::var_os("UPDATE").is_some() {
            std::fs::write(path, &text).unwrap();
        }
        assert_eq!(std::fs::read_to_string(path).unwrap(), text, "run again with UPDATE=1");
    }

    #[test]
    fn every_page_is_checked() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/guide");
        for entry in std::fs::read_dir(dir).unwrap() {
            let name = entry.unwrap().file_name().into_string().unwrap();
            let page = name.trim_end_matches(".md");
            assert!(super::PAGES.contains(&page), "add {page} to PAGES");
        }
    }
}
