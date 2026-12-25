//! An ergonomic web framework, modelled after [ElysiaJS](https://elysiajs.com).
//!
//! Start with [`Tsunagi`], which collects routes, hooks and plugins. Handlers
//! are functions whose arguments implement [`Extract`] and whose result
//! implements [`IntoResponse`]. Input and output types are marked with
//! [`#[model]`](macro@model).
//!
//! ```no_run
//! use tsunagi::{Params, Tsunagi};
//!
//! # #[tokio::main] async fn main() -> std::io::Result<()> {
//! Tsunagi::new()
//!     .get("/", || "Hello tsunagi")
//!     .get("/double/:n", |n: Params<u32>| *n * 2)
//!     .listen("127.0.0.1:3000")
//!     .await
//! # }
//! ```
#![warn(missing_docs)]

extern crate self as tsunagi;

mod app;
mod body;
mod context;
mod cors;
mod error;
mod extract;
mod file;
mod handler;
mod openapi;
mod response;
mod router;
pub mod schema;
mod server;
mod socket;
mod sse;
mod trace;
mod typescript;
mod values;

pub use app::{App, BuildError, Plugin, RouteOptions, Tsunagi};
pub use body::{RequestBody, ResponseBody};
pub use bytes::Bytes;
pub use context::Context;
pub use cookie::Cookie;
pub use cors::Cors;
pub use error::{Error, ErrorCode};
pub use extract::{
    Body, Cookies, Derived, Extract, Headers, Params, Query, RemoteAddr, Set, SignedCookies, State,
};
pub use file::File;
pub use handler::{Handler, IntoOutcome};
pub use http::{HeaderMap, Method, StatusCode, Uri, header};
pub use openapi::{OpenApi, Operation};
pub use response::{Html, IntoResponse, Json, Redirect, Response, Status, redirect, status};
pub use schema::Schema;
pub use socket::{Frame, SocketMessage, Topics, WebSocket};
pub use sse::{Event, Events, Sse, sse};
pub use trace::{ServerTiming, Stage, Trace};
pub use tsunagi_macros::{Schema, model};

/// An HTTP request, as accepted by [`App::handle`].
pub type Request<B = RequestBody> = http::Request<B>;

/// Used by the macros. Not part of the public API.
#[doc(hidden)]
pub mod __private {
    pub use crate::schema::{Object, keyed, one_of, put, tagged};
    pub use crate::socket::{decode_json, encode_json};
    pub use regex::Regex;
    pub use serde;
    pub use serde_json::{Value, json};
}

/// Compiles and runs the examples of the README.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
