# Models

`#[model]` turns a struct or enum into something tsunagi can receive, check, send and document.

```rust
use tsunagi::model;

/// Doc comments end up in the documentation.
#[model]
struct Article {
    #[t(min_length = 1, max_length = 120)]
    title: String,
    /// Optional fields may be left out.
    subtitle: Option<String>,
    #[t(max_items = 5)]
    tags: Vec<String>,
    author: Author,
}

#[model]
struct Author {
    #[t(format = "email")]
    email: String,
}
```

It derives serde's `Serialize` and `Deserialize` for you. You do not need serde as a dependency.

## Constraints

Constraints go into `#[t(…)]`. They also work on an `Option`, where they only apply if there is a value.

| Constraint | For | Meaning |
| --- | --- | --- |
| `min_length`, `max_length` | text | number of characters |
| `pattern = "^[a-z]+$"` | text | must contain a match of the regular expression |
| `format = "email"` | text | `email`, `uuid`, `uri`, `date`, `date-time`, `ipv4` or `ipv6` |
| `minimum`, `maximum` | numbers | the limit itself is allowed |
| `min_items`, `max_items` | lists | number of items |
| `max_size` | files | size in bytes |
| `content_type = "image/*"` | files | the type the client claims |
| `description`, `example` | all | only for the documentation |

Using a constraint on the wrong type does not compile. Neither does an invalid pattern.

## Enums

```rust
use tsunagi::model;

#[model]
#[serde(rename_all = "lowercase")]
enum Sort {
    Newest,
    Oldest,
}

#[model]
#[serde(tag = "type", rename_all = "snake_case")]
enum Shape {
    Circle { #[t(minimum = 0)] radius: f64 },
    Point,
}
```

`Sort` is one of the texts `"newest"` and `"oldest"`. `Shape` is an object such as `{ "type": "circle", "radius": 2 }`.

## Changing names and defaults

Serde's attributes work and are reflected in the documentation: `rename`, `rename_all`, `default`, `skip`, `skip_serializing_if` and `tag` on enums.

```rust
use tsunagi::model;

#[model]
#[serde(rename_all = "camelCase")]
struct Settings {
    dark_mode: bool, // darkMode
    #[serde(default)]
    volume: u8, // 0 if left out
}
```

Attributes that change the format in a way the documentation could not follow, such as `flatten`, `untagged` or `with`, are rejected by the compiler. Implement `Schema` by hand for such types.

## Your own rules

A struct wrapping one value can have constraints of its own, and be used everywhere:

```rust
use tsunagi::model;

#[model]
struct Username(#[t(min_length = 3, pattern = "^[a-z0-9_]+$")] String);

#[model]
struct Account {
    name: Username,
}
```

For rules no constraint covers, implement `Schema` instead of using `#[model]`. That is also how you bring in types from other crates.

```rust
use serde::{Deserialize, Serialize};
use tsunagi::{
    Schema,
    schema::{Issue, Path, Registry},
};

#[derive(Serialize, Deserialize)]
struct Even(u32);

impl Schema for Even {
    fn schema(_: &mut Registry) -> serde_json::Value {
        serde_json::json!({ "type": "integer", "multipleOf": 2 })
    }

    fn validate(&self, path: &mut Path, issues: &mut Vec<Issue>) {
        if self.0 % 2 != 0 {
            path.report(issues, "must be even");
        }
    }
}
```
