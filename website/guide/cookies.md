# Cookies

Take `Cookies` to read and set them.

```rust
use tsunagi::{Cookies, Tsunagi};

let app = Tsunagi::new()
    .get("/theme", |cookies: Cookies| cookies.get("theme").unwrap_or("light".into()))
    .post("/theme/dark", |cookies: Cookies| cookies.set(("theme", "dark")))
    .delete("/theme", |cookies: Cookies| cookies.remove("theme"));
# app.build();
```

A cookie applies to the whole site unless you give it a path. For everything else, build a `Cookie`:

```rust
use tsunagi::{Cookie, Cookies, Tsunagi};

let app = Tsunagi::new().post("/consent", |cookies: Cookies| {
    cookies.set(Cookie::build(("consent", "yes")).http_only(true).secure(true));
});
# app.build();
```

## Signed cookies

Everyone can change their cookies. `SignedCookies` carry a signature, so that you notice. A changed cookie is treated as if it was not there.

```rust
use tsunagi::{Cookie, SignedCookies, Status, Tsunagi, status};

fn me(cookies: SignedCookies) -> Result<String, Status<&'static str>> {
    cookies.get("user").ok_or(status(401, "Log in first"))
}

# let secret = "x".repeat(32);
let app = Tsunagi::new()
    .cookie_secrets([secret])
    .post("/login", |cookies: SignedCookies| {
        cookies.set(Cookie::build(("user", "mio")).http_only(true).secure(true));
    })
    .get("/me", me);
# app.build();
```

A secret has at least 32 bytes. Create one with `openssl rand -base64 48` and keep it out of your code, for example in an environment variable.

To replace a secret, put the new one first and keep the old one for a while:

```rust
# use tsunagi::Tsunagi;
# let (new, old) = ("n".repeat(32), "o".repeat(32));
let app = Tsunagi::new().cookie_secrets([new, old]);
# app.build();
```

New cookies are signed with the first secret. The others are still accepted, so nobody is logged out.

::: warning
Signed does not mean secret: clients can still read the value. A signature also does not expire, so a copied cookie stays valid. For logins, store a random session ID that you can look up and revoke.
:::
