# TypeScript client

tsunagi generates a client for your frontend, in the style of Elysia's Eden. Paths become properties, and everything is typed: parameters, bodies, responses, events and WebSocket messages.

```rust,no_run
# let app = tsunagi::Tsunagi::new().build();
std::fs::write("web/src/api.ts", app.typescript())?;
# Ok::<_, std::io::Error>(())
```

The result is a single file without dependencies. Commit it, and let a test tell you when it is outdated:

```rust,no_run
# fn app() -> tsunagi::Tsunagi { tsunagi::Tsunagi::new() }
#[test]
fn client_is_up_to_date() {
    let code = app().build().typescript();
    if std::fs::read_to_string("web/src/api.ts").ok().as_deref() != Some(&*code) {
        std::fs::write("web/src/api.ts", code).unwrap();
        panic!("the client was outdated and is updated now");
    }
}
```

## Requests

```ts
import { client } from './api'

const api = client('https://api.example.com')

await api.get() //                                       GET  /
await api.users({ id: 7 }).get() //                      GET  /users/7
await api.users.post({ name: 'Mio', age: 20 }) //        POST /users
await api.search.get({ query: { q: 'eel', limit: 5 } }) // GET  /search?q=eel&limit=5
await api['my-path'].delete() //                         DELETE /my-path
```

The body is the first argument, `query`, `headers` and `signal` go into the second. Methods without a body take only the latter.

## Results

A result has either `data` or an `error`. Once you have checked for the error, TypeScript knows the type of the data.

```ts
const { data, error } = await api.users({ id: 7 }).get()
if (error) {
  console.log(error.status, error.value)
} else {
  console.log(data.name)
}
```

Only a failed connection throws.

The types of your models are exported as well:

```ts
import type { Models } from './api'

function greet(user: Models.User) {
  return `Hi ${user.name}`
}
```

## Uploads

Give a `File` or `Blob` where the model has a [`File`](./uploads):

```ts
await api.pictures.post({ title: 'Me', picture: input.files[0] })
```

## Events and WebSockets

[Server-sent events](./events) are something you can loop over. Leaving the loop closes the connection.

```ts
const { data: events } = await api.countdown.get()
for await (const { data } of events ?? []) console.log(data)
```

[WebSockets](./websockets) are opened with `subscribe`:

```ts
const room = api.rooms({ room: 'lobby' }).subscribe()

room.subscribe((message) => console.log(message.text))
room.send({ name: 'mio', text: 'Hello' })
room.close()
```

## Options

```ts
const api = client('https://api.example.com', {
  // Sent with every request. May also be async.
  headers: () => ({ authorization: `Bearer ${token}` }),
  // Anything else for fetch, such as cookies for other origins.
  init: { credentials: 'include' },
})
```

If the API has the same origin as the page, use `client('')`.
