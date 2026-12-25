use std::{
    fmt,
    sync::{Arc, Mutex},
};

use http::{HeaderValue, StatusCode, header};
use serde_json::json;

use crate::{IntoResponse, Response, ResponseBody, Status, schema::Issue};

/// What went wrong, for matching in `on_error` hooks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ErrorCode {
    /// No route matches the request.
    NotFound,
    /// The body could not be read or parsed.
    Parse,
    /// The input does not match its schema.
    Validation,
    /// The code returned an error on purpose, with [`status`](crate::status).
    Status(StatusCode),
    /// A WebSocket was closed while sending.
    Disconnected,
    /// Any other error returned by a handler or hook.
    Internal,
}

/// An error on its way to the client.
///
/// Every type implementing [`std::error::Error`] converts into it, so `?` works
/// in handlers. Such errors answer with a plain 500: their message is logged and
/// available to `on_error` hooks, but never sent to the client.
#[derive(Clone)]
pub struct Error(Arc<Inner>);

struct Inner {
    code: ErrorCode,
    status: StatusCode,
    message: String,
    source: Option<Box<dyn std::error::Error + Send + Sync>>,
    /// The prepared response. Rendered at most once, hence the `take`.
    response: Mutex<Option<Response>>,
}

impl Error {
    fn new(code: ErrorCode, status: StatusCode, message: String) -> Self {
        Self(Arc::new(Inner { code, status, message, source: None, response: Mutex::new(None) }))
    }

    /// An internal error with a message for the log.
    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::Internal, StatusCode::INTERNAL_SERVER_ERROR, message.into())
    }

    /// The input was malformed. The message is sent to the client.
    pub fn parse(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::Parse, StatusCode::BAD_REQUEST, message.into())
    }

    pub(crate) fn disconnected(message: impl Into<String>) -> Self {
        // The status never gets anywhere.
        Self::new(ErrorCode::Disconnected, StatusCode::INTERNAL_SERVER_ERROR, message.into())
    }

    pub(crate) fn not_found() -> Self {
        Self::new(ErrorCode::NotFound, StatusCode::NOT_FOUND, "NOT_FOUND".into())
    }

    pub(crate) fn body_too_large() -> Self {
        let status = StatusCode::PAYLOAD_TOO_LARGE;
        Self::new(ErrorCode::Parse, status, "the body is too large".into())
    }

    pub(crate) fn unsupported_media_type(found: &str) -> Self {
        let status = StatusCode::UNSUPPORTED_MEDIA_TYPE;
        Self::new(ErrorCode::Parse, status, format!("unsupported content type `{found}`"))
    }

    /// `on` names the part of the request: `body`, `query`, `params` or `headers`.
    pub(crate) fn validation(on: &str, issues: &[Issue]) -> Self {
        let status = StatusCode::UNPROCESSABLE_ENTITY;
        let (property, message) =
            issues.first().map_or(("", ""), |issue| (issue.path.as_str(), issue.message.as_str()));
        let body = json!({
            "type": "validation",
            "on": on,
            "property": property,
            "message": message,
            "errors": issues,
        });
        let text = format!("invalid {on}: {property} {message}");
        let mut response = http::Response::new(ResponseBody::from(body.to_string()));
        *response.status_mut() = status;
        response
            .headers_mut()
            .insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
        let error = Inner {
            code: ErrorCode::Validation,
            status,
            message: text,
            source: None,
            response: Mutex::new(Some(response)),
        };
        Self(Arc::new(error))
    }

    /// The kind of error.
    pub fn code(&self) -> ErrorCode {
        self.0.code
    }

    /// The status the client gets unless a hook changes it.
    pub fn status(&self) -> StatusCode {
        self.0.status
    }

    /// Describes the error. For internal errors this may contain details that
    /// should not reach the client.
    pub fn message(&self) -> &str {
        &self.0.message
    }

    /// The original error, if it is a `T`.
    pub fn downcast_ref<T: std::error::Error + 'static>(&self) -> Option<&T> {
        self.0.source.as_ref()?.downcast_ref()
    }

    pub(crate) fn render(&self) -> Response {
        let prepared = self.0.response.lock().expect("not poisoned").take();
        prepared.unwrap_or_else(|| {
            let text = match self.0.code {
                ErrorCode::Internal => "INTERNAL_SERVER_ERROR".to_owned(),
                _ => self.0.message.clone(),
            };
            let mut response = http::Response::new(ResponseBody::from(text));
            *response.status_mut() = self.0.status;
            response.headers_mut().insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static("text/plain; charset=utf-8"),
            );
            response
        })
    }
}

impl<E: std::error::Error + Send + Sync + 'static> From<E> for Error {
    fn from(source: E) -> Self {
        Self(Arc::new(Inner {
            code: ErrorCode::Internal,
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: source.to_string(),
            source: Some(Box::new(source)),
            response: Mutex::new(None),
        }))
    }
}

impl<T: IntoResponse> From<Status<T>> for Error {
    fn from(value: Status<T>) -> Self {
        let status = value.0;
        match value.into_response() {
            Ok(response) => Self(Arc::new(Inner {
                code: ErrorCode::Status(status),
                status,
                message: status.to_string(),
                source: None,
                response: Mutex::new(Some(response)),
            })),
            Err(err) => err,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0.message)
    }
}

impl fmt::Debug for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Error")
            .field("code", &self.0.code)
            .field("status", &self.0.status)
            .field("message", &self.0.message)
            .field("source", &self.0.source)
            .finish()
    }
}
