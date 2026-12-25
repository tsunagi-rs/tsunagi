use std::{
    any::{TypeId, type_name},
    collections::HashMap,
    sync::{Arc, OnceLock},
};

use bytes::Bytes;
use http::{Method, Uri};
use serde_json::{Map, Value, json};

use crate::{
    Derived, Error, Html, Plugin, Response, Schema, Tsunagi,
    app::Detail,
    router::Pattern,
    schema::{Registry, optional},
};

/// Something an argument relies on, checked when the app is built.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Need {
    State(TypeId, &'static str),
    Derived(TypeId, &'static str),
    Body,
    Response,
    Error,
    Socket,
    CookieSecret,
    Trace,
}

impl Need {
    pub(crate) fn state<T: 'static>() -> Self {
        Self::State(TypeId::of::<T>(), type_name::<T>())
    }
    pub(crate) fn derived<T: 'static>() -> Self {
        Self::Derived(TypeId::of::<Derived<T>>(), type_name::<T>())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Location {
    Path,
    Query,
    Header,
}

impl Location {
    fn name(self) -> &'static str {
        match self {
            Self::Path => "path",
            Self::Query => "query",
            Self::Header => "header",
        }
    }
}

/// Describes a route while the app is built.
pub struct Operation {
    pub(crate) registry: Registry,
    pub(crate) names: Vec<String>,
    pub(crate) needs: Vec<Need>,
    pub(crate) provides: Vec<TypeId>,
    pub(crate) problems: Vec<String>,
    parameters: Vec<Value>,
    body: Option<Value>,
    responses: Map<String, Value>,
    /// The messages of a WebSocket.
    socket: Option<Value>,
    validates: bool,
    has_raw_body: bool,
}

impl Operation {
    pub(crate) fn new(registry: Registry, path: &Pattern) -> Self {
        Self {
            registry,
            names: path.names().map(ToOwned::to_owned).collect(),
            needs: Vec::new(),
            provides: Vec::new(),
            problems: Vec::new(),
            parameters: Vec::new(),
            body: None,
            responses: Map::new(),
            socket: None,
            validates: false,
            has_raw_body: false,
        }
    }

    /// The named schemas.
    pub fn registry(&mut self) -> &mut Registry {
        &mut self.registry
    }

    /// Has the body read before the handler and most hooks run.
    pub fn needs_body(&mut self) {
        self.need(Need::Body);
    }

    /// Documents a body that is taken as it is, unless something else reads it
    /// as a type.
    pub(crate) fn raw_body(&mut self) {
        self.needs_body();
        self.has_raw_body = true;
    }

    /// Documents the successful response.
    pub fn response(&mut self, content_type: &str, schema: Value) {
        self.responses.insert(content_type.to_owned(), json!({ "schema": schema }));
    }

    pub(crate) fn socket(&mut self, receive: Value, send: Value) {
        // From the view of the server, like the rest of the document.
        self.socket = Some(json!({ "receive": receive, "send": send }));
    }

    pub(crate) fn need(&mut self, need: Need) {
        self.needs.push(need);
    }

    pub(crate) fn provide<T: 'static>(&mut self) {
        self.provides.push(TypeId::of::<Derived<T>>());
    }

    pub(crate) fn body<T: Schema>(&mut self) {
        self.needs_body();
        self.validates = true;
        // The handler is described first; it wins over hooks.
        if self.body.is_none() {
            let schema = T::schema(&mut self.registry);
            let resolved = self.registry.resolve(&schema);
            let has_file = |schema: &Value| {
                let mut schema = self.registry.resolve(schema);
                if schema["type"] == "array" {
                    schema = self.registry.resolve(&schema["items"]);
                }
                schema["format"] == "binary"
            };
            let content_type = if resolved["type"] == "string" {
                "text/plain"
            } else if resolved["properties"].as_object().is_some_and(|p| p.values().any(has_file)) {
                "multipart/form-data"
            } else {
                "application/json"
            };
            self.body = Some(json!({
                "required": !T::OPTIONAL,
                "content": { content_type: { "schema": schema } },
            }));
        }
    }

    pub(crate) fn parameters<T: Schema>(&mut self, location: Location) {
        self.validates = true;
        let schema = T::schema(&mut self.registry);
        let object = self.registry.resolve(&schema).clone();
        let Some(properties) = object["properties"].as_object() else {
            let is_map = object["type"].is_null() || object["type"] == "object";
            if location != Location::Path {
                if object.get("oneOf").is_some() || !is_map {
                    let place = location.name();
                    self.problems
                        .push(format!("reads the {place} into something not a struct or map"));
                }
                return;
            }
            // A plain value, like `Params<u64>`.
            match self.names.as_slice() {
                [] if T::OPTIONAL || is_map => {}
                [] => self.problems.push("takes `Params`, but its path has no parameters".into()),
                [name] => {
                    let name = name.clone();
                    self.parameter(location, &name, true, &schema);
                }
                _ if is_map => {}
                _ => self.problems.push("needs a struct in `Params` for several parameters".into()),
            }
            return;
        };
        let required = |name: &str| {
            object["required"].as_array().is_some_and(|all| all.iter().any(|r| r == name))
        };
        for (name, schema) in properties {
            if location == Location::Path && !self.names.contains(name) {
                if required(name) {
                    let message = format!("takes `Params` with `{name}`, which its path lacks");
                    self.problems.push(message);
                }
                continue;
            }
            self.parameter(location, name, required(name), schema);
        }
    }

    fn parameter(&mut self, location: Location, name: &str, required: bool, schema: &Value) {
        let place = location.name();
        if self.parameters.iter().any(|p| p["in"] == place && p["name"] == name) {
            return;
        }
        // Text cannot be null, so `Option` shows only as "not required".
        let mut schema = schema.clone();
        if let Some(Value::Object(inner)) = optional(&schema).cloned() {
            let outer = schema.as_object_mut().expect("has anyOf");
            outer.remove("anyOf");
            for (key, value) in inner {
                // Constraints of the field are stricter than those of its type.
                outer.entry(key).or_insert(value);
            }
        }
        let mut parameter = json!({
            "name": name,
            "in": place,
            "required": required || location == Location::Path,
        });
        if let Some(description) = schema.as_object_mut().and_then(|s| s.remove("description")) {
            parameter["description"] = description;
        }
        parameter["schema"] = schema;
        self.parameters.push(parameter);
    }

    fn document(&mut self, detail: &Detail) -> Value {
        // Whatever the route does not type itself still has to be listed.
        for name in self.names.clone() {
            self.parameter(Location::Path, &name, true, &json!({ "type": "string" }));
        }
        let mut success = json!({ "description": "Success" });
        if !self.responses.is_empty() {
            success["content"] = std::mem::take(&mut self.responses).into();
        }
        let mut out = json!({ "responses": { "200": success } });
        if let Some(socket) = self.socket.take() {
            // OpenAPI cannot describe WebSockets.
            out["responses"] = json!({ "101": { "description": "Switches to a WebSocket" } });
            out["x-websocket"] = socket;
        }
        if self.validates {
            out["responses"]["422"] = json!({ "description": "The input is invalid" });
        }
        if !self.parameters.is_empty() {
            out["parameters"] = std::mem::take(&mut self.parameters).into();
        }
        if self.has_raw_body && self.body.is_none() {
            let schema = json!({ "type": "string", "format": "binary" });
            self.body = Some(json!({
                "required": true,
                "content": { "application/octet-stream": { "schema": schema } },
            }));
        }
        if let Some(body) = self.body.take() {
            out["requestBody"] = body;
        }
        for (key, value) in [("summary", &detail.summary), ("description", &detail.description)] {
            if let Some(value) = value {
                out[key] = value.clone().into();
            }
        }
        if !detail.tags.is_empty() {
            out["tags"] = detail.tags.clone().into();
        }
        if detail.deprecated {
            out["deprecated"] = true.into();
        }
        out
    }
}

/// Serves an OpenAPI document of all routes, with an interactive page.
///
/// ```
/// # use tsunagi::{OpenApi, Tsunagi};
/// let app = Tsunagi::new().plugin(OpenApi::new("My API", "1.0.0"));
/// ```
///
/// The page is at `/openapi` and loads [Scalar] from a CDN; the document is at
/// `/openapi/json`.
///
/// [Scalar]: https://scalar.com
#[derive(Debug, Clone)]
pub struct OpenApi {
    title: String,
    version: String,
    description: Option<String>,
    path: String,
    document: Arc<OnceLock<Bytes>>,
}

impl OpenApi {
    /// Names the API and its version.
    pub fn new(title: impl Into<String>, version: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            version: version.into(),
            description: None,
            path: "/openapi".into(),
            document: Arc::default(),
        }
    }

    /// Describes the API, in Markdown.
    pub fn description(mut self, text: impl Into<String>) -> Self {
        self.description = Some(text.into());
        self
    }

    /// Serves the page somewhere other than `/openapi`.
    pub fn path(mut self, path: impl Into<String>) -> Self {
        self.path = path.into();
        self
    }

    pub(crate) fn publish(&self, collector: &Collector) {
        let mut info = json!({ "title": self.title, "version": self.version });
        if let Some(description) = &self.description {
            info["description"] = description.clone().into();
        }
        let document = json!({
            "openapi": "3.1.0",
            "info": info,
            "paths": collector.paths,
            "components": { "schemas": collector.schemas },
        });
        let _ = self.document.set(document.to_string().into());
    }
}

impl Plugin for OpenApi {
    fn apply(self, app: Tsunagi) -> Tsunagi {
        let path = self.path.trim_end_matches('/').to_owned();
        let escape =
            |text: &str| text.replace('&', "&amp;").replace('<', "&lt;").replace('"', "&quot;");
        let title = escape(&self.title);
        let page = move |uri: Uri| {
            // Relative, so that it also works below a prefix or behind a proxy.
            let url = match uri.path().rsplit('/').next() {
                None | Some("") => "json".to_owned(),
                Some(last) => format!("{}/json", escape(last)),
            };
            Html(format!(
                r#"<!doctype html>
<html>
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{title}</title>
</head>
<body>
<script id="api-reference" data-url="{url}"></script>
<script src="https://cdn.jsdelivr.net/npm/@scalar/api-reference"></script>
</body>
</html>
"#
            ))
        };
        let document = self.document.clone();
        let json = move || -> Result<Response, Error> {
            let document = document.get().ok_or_else(|| Error::internal("app is not built"))?;
            let mut response = http::Response::new(document.clone().into());
            response.headers_mut().insert(
                http::header::CONTENT_TYPE,
                http::HeaderValue::from_static("application/json"),
            );
            Ok(response)
        };
        app.get_with(&path, page, |route| route.hide())
            .get_with(&format!("{path}/json"), json, |route| route.hide())
            .document(self)
    }
}

/// Gathers the documentation of all routes.
#[derive(Default)]
pub(crate) struct Collector {
    /// Path and parameter names by shape: OpenAPI does not allow `/{a}` next to
    /// `/{b}`.
    shapes: HashMap<String, (String, Vec<String>)>,
    paths: Map<String, Value>,
    pub(crate) schemas: Map<String, Value>,
}

impl Collector {
    pub(crate) fn finish(self) -> Value {
        json!({ "paths": self.paths, "components": { "schemas": self.schemas } })
    }

    pub(crate) fn add(
        &mut self,
        method: Option<&Method>,
        path: &Pattern,
        op: &mut Operation,
        detail: &Detail,
    ) {
        // OpenAPI has no notion of "any method", nor of other methods.
        const KNOWN: [&str; 7] = ["GET", "PUT", "POST", "DELETE", "OPTIONS", "HEAD", "PATCH"];
        let Some(method) = method.filter(|m| KNOWN.contains(&m.as_str())) else { return };
        let (key, names) = self
            .shapes
            .entry(path.shape())
            .or_insert_with(|| (path.to_openapi(), op.names.clone()));
        let mut document = op.document(detail);
        for parameter in document["parameters"].as_array_mut().into_iter().flatten() {
            let position = op.names.iter().position(|name| parameter["name"] == *name);
            if let Some(position) = position.filter(|_| parameter["in"] == "path") {
                parameter["name"] = names[position].clone().into();
            }
        }
        let item = self.paths.entry(key.clone()).or_insert_with(|| json!({}));
        item[method.as_str().to_ascii_lowercase()] = document;
    }
}
