# Input

A handler gets its input through its arguments. Each has a wrapper that says where the value comes from.

| Argument | From |
| --- | --- |
| `Body<T>` | the body: JSON, a form or plain text |
| `Query<T>` | the query string |
| `Params<T>` | the path |
| `Headers<T>` | the headers |

`T` is usually a [model](./models). The wrappers give direct access to its fields; `.0` takes the value out.

```rust
use tsunagi::{Body, Params, Query, Tsunagi, model};

#[model]
struct Search {
    q: String,
    #[t(maximum = 100)]
    limit: Option<u32>,
    #[serde(default)]
    tag: Vec<String>, // ?tag=a&tag=b
}

#[model]
struct Comment {
    #[t(min_length = 1)]
    text: String,
}

let app = Tsunagi::new()
    .get("/search", |search: Query<Search>| format!("looking for {}", search.q))
    .post("/posts/:id/comments", |post: Params<u64>, comment: Body<Comment>| {
        format!("{} on post {}", comment.text, *post)
    });
# app.build();
```

Text from the path, the query, headers and forms is converted to the type of the field, so `limit` is a real number.

## Headers

Header names are lowercase with dashes:

```rust
use tsunagi::{Headers, Tsunagi, model};

#[model]
#[serde(rename_all = "kebab-case")]
struct Client {
    x_client_version: String, // x-client-version
}

let app = Tsunagi::new().get("/", |client: Headers<Client>| client.0.x_client_version);
# app.build();
```

For all headers as they are, take a `HeaderMap`.

## When the input is wrong

Input is checked before the handler runs. If it does not fit, the client gets status 422 and all problems at once:

```json
{
  "type": "validation",
  "on": "body",
  "property": "/name",
  "message": "must have at least 3 characters",
  "errors": [
    { "path": "/name", "message": "must have at least 3 characters" },
    { "path": "/age", "message": "must be at least 18" }
  ]
}
```

A body that is not even valid JSON is answered with 400, one that is too large with 413, and one of an unknown type with 415. All of these pass through [`on_error`](./errors), where you can change them.

## Everything else

| Argument | What it is |
| --- | --- |
| `Bytes` | the raw body |
| `HeaderMap`, `Method`, `Uri` | parts of the request |
| `RemoteAddr` | the address of the client |
| `Cookies`, `SignedCookies` | [cookies](./cookies) |
| `Set` | changes the [response](./responses) |
| `State<T>` | [shared state](./plugins#state) |
| `Derived<T>` | a value from a [hook](./lifecycle#values-for-each-request) |
| `Topics` | publishes to [WebSockets](./websockets) |
| `Trace` | how long each stage took |

A handler takes up to eight arguments. You can add your own by implementing `Extract`:

```rust
use tsunagi::{Context, Error, Extract, Tsunagi, status};

struct Language(String);

impl Extract for Language {
    fn extract(ctx: &mut Context) -> Result<Self, Error> {
        match ctx.headers().get("accept-language").and_then(|v| v.to_str().ok()) {
            Some(value) => Ok(Self(value.to_owned())),
            None => Err(status(400, "Which language?").into()),
        }
    }
}

let app = Tsunagi::new().get("/", |language: Language| language.0);
# app.build();
```
