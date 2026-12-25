use std::{
    any::{TypeId, type_name},
    sync::{Arc, OnceLock},
};

use bytes::Bytes;
use http::Method;
use serde_json::{Map, Value, json};

use crate::{
    Derived, Error, Html, Plugin, Response, Schema, Tsunagi, app::Detail, router::Pattern,
    schema::Registry,
};

/// Something an argument relies on, checked when the app is built.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Need {
    State(TypeId, &'static str),
    Derived(TypeId, &'static str),
    Body,
    Response,
    Error,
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
    validates: bool,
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
            validates: false,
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

    /// Documents the successful response.
    pub fn response(&mut self, content_type: &str, schema: Value) {
        self.responses.insert(content_type.to_owned(), json!({ "schema": schema }));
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
            let is_text = self.registry.resolve(&schema)["type"] == "string";
            let content_type = if is_text { "text/plain" } else { "application/json" };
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
            // A plain value, like `Params<u64>`.
            if location == Location::Path {
                match self.names.len() {
                    0 if T::OPTIONAL => {}
                    0 => {
                        self.problems.push("takes `Params`, but its path has no parameters".into())
                    }
                    1 => {}
                    _ => self
                        .problems
                        .push("needs a struct in `Params` for several parameters".into()),
                }
                for name in self.names.clone() {
                    self.parameter(location, &name, true, &schema);
                }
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
        let place = match location {
            Location::Path => "path",
            Location::Query => "query",
            Location::Header => "header",
        };
        if self.parameters.iter().any(|p| p["in"] == place && p["name"] == name) {
            return;
        }
        // Text cannot be null, so `Option` shows only as "not required".
        let mut schema = schema.clone();
        if let Some([inner, null]) = schema["anyOf"].as_array().map(Vec::as_slice)
            && null["type"] == "null"
        {
            let inner = inner.clone();
            let outer = schema.as_object_mut().expect("has anyOf");
            outer.remove("anyOf");
            if let Value::Object(inner) = inner {
                outer.extend(inner);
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
        if self.validates {
            out["responses"]["422"] = json!({ "description": "The input is invalid" });
        }
        if !self.parameters.is_empty() {
            out["parameters"] = std::mem::take(&mut self.parameters).into();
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
        // Relative, so that it also works below a prefix.
        let last = path.rsplit('/').next().unwrap_or_default();
        let page = Bytes::from(format!(
            r#"<!doctype html>
<html>
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{}</title>
</head>
<body>
<script id="api-reference" data-url="{}/json"></script>
<script src="https://cdn.jsdelivr.net/npm/@scalar/api-reference"></script>
</body>
</html>
"#,
            escape(&self.title),
            escape(last),
        ));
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
        app.get_with(&path, move || Html(page.clone()), |route| route.hide())
            .get_with(&format!("{path}/json"), json, |route| route.hide())
            .document(self)
    }
}

/// Gathers the documentation of all routes.
#[derive(Default)]
pub(crate) struct Collector {
    paths: Map<String, Value>,
    pub(crate) schemas: Map<String, Value>,
}

impl Collector {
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
        let item = self.paths.entry(path.to_openapi()).or_insert_with(|| json!({}));
        item[method.as_str().to_ascii_lowercase()] = op.document(detail);
    }
}
