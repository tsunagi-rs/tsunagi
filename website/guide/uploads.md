# Uploads

A `File` in a model is read from a multipart form, as sent by HTML forms and `FormData`.

```rust
use tsunagi::{Body, File, Tsunagi, model};

#[model]
struct Upload {
    title: String,
    #[t(max_size = 5_000_000, content_type = "image/*")]
    picture: File,
    #[serde(default)]
    #[t(max_items = 3)]
    more: Vec<File>,
}

let app = Tsunagi::new().post_with(
    "/pictures",
    |upload: Body<Upload>| async move {
        // tokio::fs::write("somewhere", &upload.picture.data).await?;
        format!("{}: {} bytes", upload.title, upload.picture.data.len())
    },
    |route| route.body_limit(20_000_000),
);
# app.build();
```

A file has a `name`, a `content_type` and its `data`. An empty file input counts as no file, so use `Option<File>` if it is optional.

```sh
curl localhost:3000/pictures -F title=Eel -F picture=@eel.png
```

## Limits

Bodies are limited to 2 MiB. Raise the limit for the routes that need it with `body_limit`, as above. `Tsunagi::body_limit` changes it for the whole app.

Uploads are kept in memory. For really large files, let the browser upload to an object storage directly.

::: warning
The name and the type come from the client and may be anything. Never use the name as a path, and look at the content itself before you trust the type.
:::
