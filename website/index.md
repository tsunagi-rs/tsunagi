---
layout: page
title: tsunagi
titleTemplate: A web framework for Rust
sidebar: false
aside: false
---

<script setup>
import Landing from './.vitepress/theme/Landing.vue'
</script>

<Landing>

<template #handlers>

```rust
# use tsunagi::model;
# #[model] struct User { name: String }
# #[model] struct Search { q: String, limit: Option<u32> }
# fn find_user(id: u64) -> String { id.to_string() }
# async fn run_search(q: &str, _limit: Option<u32>) -> String { q.into() }
use tsunagi::{Body, Params, Query, Tsunagi};

Tsunagi::new()
    .get("/", || "Hello")
    .get("/users/:id", |id: Params<u64>| find_user(*id))
    .get("/search", |search: Query<Search>| async move {
        run_search(&search.q, search.limit).await
    })
    .post("/users", |user: Body<User>| user.0)
# .build();
```

</template>

<template #hooks>

```rust
# use tsunagi::{Derived, SignedCookies, Tsunagi, status};
# #[derive(Clone)] struct Session { name: String }
Tsunagi::new()
    .get("/", || "for everyone")
    .guard(|app| {
        app.resolve(|cookies: SignedCookies| {
            match cookies.get("user") {
                Some(name) => Ok(Session { name }),
                None => Err(status(401, "Log in first")),
            }
        })
        .get("/me", |me: Derived<Session>| format!("Hi {}", me.name))
    })
# .cookie_secrets(["0123456789abcdef0123456789abcdef"]).build();
```

</template>

<template #socket>

```rust
# use tsunagi::{Error, Params, Tsunagi, WebSocket, model};
# #[model] struct Message { text: String }
# Tsunagi::new()
.ws(
    "/rooms/:room",
    |mut ws: WebSocket<Message>, room: Params<String>| async move {
        ws.subscribe(&*room);
        while let Some(message) = ws.recv().await? {
            ws.publish(&room, &message)?;
        }
        Ok::<_, Error>(())
    },
)
# .build();
```

</template>

<template #client>

```ts
import { client } from './api'

const api = client('https://api.example.com')

const { data, error } = await api.users({ id: 7 }).get()
if (!error) console.log(data.name)

const room = api.rooms({ room: 'lobby' }).subscribe()
room.subscribe((message) => console.log(message.text))
```

</template>

</Landing>
