use http::{HeaderMap, Method, StatusCode, header};

use crate::{Plugin, Set, Tsunagi};

/// Lets web pages of other origins use the API. With a list of origins, others
/// cannot open WebSockets either; include your own origin then.
///
/// ```
/// # use tsunagi::{Cors, Tsunagi};
/// let app = Tsunagi::new().plugin(Cors::origins(["https://example.com"]).credentials());
/// ```
#[derive(Debug, Clone)]
pub struct Cors {
    /// `None` allows every origin.
    origins: Option<Vec<String>>,
    credentials: bool,
}

impl Cors {
    /// Allows every origin.
    pub fn any() -> Self {
        Self { origins: None, credentials: false }
    }

    /// Allows only these origins, like `https://example.com`.
    pub fn origins<T: Into<String>>(origins: impl IntoIterator<Item = T>) -> Self {
        let origins = origins.into_iter().map(Into::into).collect();
        Self { origins: Some(origins), credentials: false }
    }

    /// Also allows cookies and other credentials.
    ///
    /// # Panics
    ///
    /// In combination with [`Cors::any`]: every website could then act in the
    /// name of your users.
    #[track_caller]
    pub fn credentials(mut self) -> Self {
        assert!(self.origins.is_some(), "CORS with credentials requires a list of origins");
        self.credentials = true;
        self
    }
}

impl Plugin for Cors {
    fn apply(self, app: Tsunagi) -> Tsunagi {
        app.on_request(move |method: Method, headers: HeaderMap, set: Set| {
            let text = |name| headers.get(name).and_then(|value| value.to_str().ok());
            let preflight =
                method == Method::OPTIONS && text(header::ACCESS_CONTROL_REQUEST_METHOD).is_some();
            let allowed = match &self.origins {
                None => Some("*"),
                Some(origins) => {
                    set.append("vary", "origin");
                    text(header::ORIGIN).filter(|origin| origins.iter().any(|o| o == origin))
                }
            };
            if let Some(origin) = allowed {
                set.header("access-control-allow-origin", origin);
                if self.credentials {
                    set.header("access-control-allow-credentials", "true");
                }
                if preflight {
                    set.header(
                        "access-control-allow-methods",
                        "GET, HEAD, POST, PUT, PATCH, DELETE",
                    );
                    if let Some(requested) = text(header::ACCESS_CONTROL_REQUEST_HEADERS) {
                        set.header("access-control-allow-headers", requested);
                        set.append("vary", "access-control-request-headers");
                    }
                }
            }
            // Browsers do not enforce CORS for WebSockets.
            let is_socket =
                text(header::UPGRADE).is_some_and(|u| u.eq_ignore_ascii_case("websocket"));
            if is_socket && allowed.is_none() && headers.contains_key(header::ORIGIN) {
                return Some(StatusCode::FORBIDDEN);
            }
            preflight.then_some(StatusCode::NO_CONTENT)
        })
    }
}
