use std::{any::TypeId, collections::HashSet, fmt, panic::AssertUnwindSafe, sync::Arc};

use futures_util::FutureExt;
use http::{Method, StatusCode};
use serde_json::Value;
use tracing::Instrument;

use crate::{
    Context, Error, ErrorCode, OpenApi, Operation, RequestBody, Response, ResponseBody, Topics,
    body::Endless,
    context::{Shared, TypeMap},
    handler::{Erased, Handler, Outcome, kind},
    openapi::{Collector, Need},
    router::{Pattern, Router},
    schema::Registry,
    socket,
    trace::Stage,
};

const DEFAULT_BODY_LIMIT: usize = 2 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Request,
    Transform,
    Before,
    After,
    Map,
    Error,
    Done,
}

/// How far a hook reaches beyond the instance it was added to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scope {
    /// Only this instance and what it uses.
    Local,
    /// Also the instance using this one.
    Scoped,
    /// Also every instance further up.
    Global,
}

/// Identifies a hook or route by its named plugin and position therein.
type Origin = (Arc<Identity>, usize);

#[derive(PartialEq, Eq)]
struct Identity {
    name: String,
    seed: Option<String>,
}

#[derive(Clone)]
struct Hook {
    phase: Phase,
    scope: Scope,
    /// Lets hooks of named plugins run only once per request.
    origin: Option<Origin>,
    run: Erased<Outcome>,
}

impl Hook {
    fn new<K, M>(phase: Phase, handler: impl Handler<K, M, Value = Outcome>) -> Self {
        Self { phase, scope: Scope::Local, origin: None, run: Erased::new(handler) }
    }
}

/// Appends `new`, leaving out hooks of named plugins that are there already.
fn extend_hooks(hooks: &mut Vec<Hook>, new: impl IntoIterator<Item = Hook>) {
    for hook in new {
        if hook.origin.is_none() || hooks.iter().all(|h| h.origin != hook.origin) {
            hooks.push(hook);
        }
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Detail {
    pub summary: Option<String>,
    pub description: Option<String>,
    pub tags: Vec<String>,
    pub deprecated: bool,
    pub hidden: bool,
}

struct Definition {
    method: Option<Method>,
    path: String,
    handler: Erased<Response>,
    /// Lets routes of named plugins be added only once.
    origin: Option<Origin>,
    hooks: Vec<Hook>,
    detail: Detail,
    body_limit: Option<usize>,
    is_socket: bool,
}

/// Hooks and documentation for a single route, see
/// [`Tsunagi::get_with`].
#[derive(Default)]
pub struct RouteOptions {
    hooks: Vec<Hook>,
    detail: Detail,
    body_limit: Option<usize>,
}

/// Something that extends an app.
///
/// Implemented by [`Tsunagi`] itself, by functions from `Tsunagi` to `Tsunagi`,
/// and by ready-made plugins like [`OpenApi`].
pub trait Plugin {
    /// Adds the plugin to `app`.
    fn apply(self, app: Tsunagi) -> Tsunagi;
}

impl<F: FnOnce(Tsunagi) -> Tsunagi> Plugin for F {
    fn apply(self, app: Tsunagi) -> Tsunagi {
        self(app)
    }
}

impl Plugin for Tsunagi {
    fn apply(self, app: Tsunagi) -> Tsunagi {
        app.merge("", self)
    }
}

/// An app under construction.
///
/// Hooks apply to the routes added after them. An instance can be used in
/// another one with [`plugin`](Self::plugin); its hooks then stay its own
/// unless it is marked with [`as_scoped`](Self::as_scoped) or
/// [`as_global`](Self::as_global).
#[must_use]
pub struct Tsunagi {
    identity: Option<Arc<Identity>>,
    state: TypeMap,
    hooks: Vec<Hook>,
    routes: Vec<Definition>,
    documents: Vec<OpenApi>,
    body_limit: Option<usize>,
    cookie_secrets: Vec<Vec<u8>>,
}

impl Default for Tsunagi {
    fn default() -> Self {
        Self::new()
    }
}

macro_rules! methods {
    ($($name:ident $with:ident $method:ident,)*) => {$(
        #[doc = concat!("Adds a `", stringify!($method), "` route.")]
        pub fn $name<M>(self, path: &str, handler: impl Handler<kind::Route, M, Value = Response>) -> Self {
            self.route(Method::$method, path, handler)
        }
        #[doc = concat!("Adds a `", stringify!($method), "` route with its own hooks and documentation.")]
        pub fn $with<M>(
            self,
            path: &str,
            handler: impl Handler<kind::Route, M, Value = Response>,
            options: impl FnOnce(RouteOptions) -> RouteOptions,
        ) -> Self {
            self.add(Some(Method::$method), path, handler, options)
        }
    )*};
}

/// Generates the hook methods, named differently on apps and routes.
macro_rules! hooks {
    ($($(#[$doc:meta])* $app:ident $route:ident $kind:ident $phase:ident,)*) => {
        impl Tsunagi {$(
            $(#[$doc])*
            pub fn $app<M>(mut self, hook: impl Handler<kind::$kind, M, Value = Outcome>) -> Self {
                self.push(Hook::new(Phase::$phase, hook));
                self
            }
        )*}
        impl RouteOptions {$(
            #[doc = concat!("Like [`Tsunagi::", stringify!($app), "`], for this route only.")]
            pub fn $route<M>(mut self, hook: impl Handler<kind::$kind, M, Value = Outcome>) -> Self {
                self.hooks.push(Hook::new(Phase::$phase, hook));
                self
            }
        )*}
    };
}

hooks! {
    /// Runs before the input is validated.
    on_transform transform Effect Transform,
    /// Computes a value for each request, before the input is validated.
    /// Handlers and later hooks get it as [`Derived`](crate::Derived).
    derive derive Derive Transform,
    /// Runs after validation and before the handler. Returning a response
    /// skips the handler.
    on_before_handle before_handle Hook Before,
    /// Computes a value after validation, or fails the request. Handlers and
    /// later `before_handle` hooks get it as [`Derived`](crate::Derived).
    resolve resolve Resolve Before,
    /// Runs after the handler. Returning a response replaces the handler's.
    on_after_handle after_handle Hook After,
    /// Turns the [`Response`] into another one, for example to compress it.
    /// Does not run for errors.
    map_response map_response Map Map,
    /// Runs when anything fails, with the [`Error`] as an argument. Hooks run
    /// in order until one returns a response; without one, the error answers.
    /// A hook whose arguments are not available is skipped.
    on_error error Hook Error,
    /// Runs in the background once the response is sent.
    on_after_response after_response Effect Done,
}

impl RouteOptions {
    /// Applies reusable options, the counterpart of Elysia's macros.
    ///
    /// ```
    /// # use tsunagi::{RouteOptions, Tsunagi, status};
    /// fn role(name: &'static str) -> impl FnOnce(RouteOptions) -> RouteOptions {
    ///     move |route| {
    ///         route.tag(name).before_handle(move || (name != "admin").then(|| status(403, "no")))
    ///     }
    /// }
    ///
    /// let app = Tsunagi::new()
    ///     .get_with("/admin", || "hi", role("admin"))
    ///     .get_with("/stats", || "42", |route| route.with(role("admin")).summary("Statistics"));
    /// ```
    pub fn with(self, options: impl FnOnce(Self) -> Self) -> Self {
        options(self)
    }

    /// Limits the size of the body, instead of the app's limit. For WebSockets
    /// it applies to each message.
    pub fn body_limit(mut self, bytes: usize) -> Self {
        self.body_limit = Some(bytes);
        self
    }

    /// A short title for the documentation.
    pub fn summary(mut self, text: impl Into<String>) -> Self {
        self.detail.summary = Some(text.into());
        self
    }

    /// A longer text for the documentation, in Markdown.
    pub fn description(mut self, text: impl Into<String>) -> Self {
        self.detail.description = Some(text.into());
        self
    }

    /// Groups the route in the documentation.
    pub fn tag(mut self, tag: impl Into<String>) -> Self {
        self.detail.tags.push(tag.into());
        self
    }

    /// Marks the route as deprecated.
    pub fn deprecated(mut self) -> Self {
        self.detail.deprecated = true;
        self
    }

    /// Leaves the route out of the documentation.
    pub fn hide(mut self) -> Self {
        self.detail.hidden = true;
        self
    }
}

impl Tsunagi {
    /// An empty app.
    pub fn new() -> Self {
        Self {
            identity: None,
            state: TypeMap::default(),
            hooks: Vec::new(),
            routes: Vec::new(),
            documents: Vec::new(),
            body_limit: None,
            cookie_secrets: Vec::new(),
        }
    }

    /// An empty app to be used as a plugin in several places, named to recognize
    /// it. Its hooks then run only once per request, and its routes are added
    /// only once per path.
    ///
    /// The exception are closures that capture values: as these may differ, they
    /// are kept every time. Use [`named_with`](Self::named_with) for those.
    pub fn named(name: impl Into<String>) -> Self {
        let identity = Identity { name: name.into(), seed: None };
        Self { identity: Some(Arc::new(identity)), ..Self::new() }
    }

    /// Like [`named`](Self::named) for a plugin with settings, which `seed` has
    /// to reflect: with the same name and seed, only the first one counts.
    ///
    /// ```
    /// # use tsunagi::{Tsunagi, status};
    /// fn require(role: &'static str) -> Tsunagi {
    ///     Tsunagi::named_with("require", role)
    ///         .on_before_handle(move || (role != "admin").then(|| status(403, "no")))
    ///         .as_scoped()
    /// }
    /// ```
    pub fn named_with(name: impl Into<String>, seed: impl fmt::Display) -> Self {
        let identity = Identity { name: name.into(), seed: Some(seed.to_string()) };
        Self { identity: Some(Arc::new(identity)), ..Self::new() }
    }

    /// The origin of something added at `position`.
    fn origin(&self, captures: bool, position: usize) -> Option<Origin> {
        let identity = self.identity.as_ref()?;
        let known = !captures || identity.seed.is_some();
        known.then(|| (identity.clone(), position))
    }

    methods! {
        get get_with GET,
        post post_with POST,
        put put_with PUT,
        patch patch_with PATCH,
        delete delete_with DELETE,
        head head_with HEAD,
        options options_with OPTIONS,
    }

    /// Adds a route for any method, including unusual ones.
    pub fn route<M>(
        self,
        method: Method,
        path: &str,
        handler: impl Handler<kind::Route, M, Value = Response>,
    ) -> Self {
        self.add(Some(method), path, handler, |options| options)
    }

    /// Adds a route that matches whatever method has no route of its own.
    pub fn all<M>(
        self,
        path: &str,
        handler: impl Handler<kind::Route, M, Value = Response>,
    ) -> Self {
        self.add(None, path, handler, |options| options)
    }

    fn add<M>(
        self,
        method: Option<Method>,
        path: &str,
        handler: impl Handler<kind::Route, M, Value = Response>,
        options: impl FnOnce(RouteOptions) -> RouteOptions,
    ) -> Self {
        self.define(method, path, Erased::new(handler), false, options)
    }

    /// Adds a WebSocket.
    ///
    /// ```
    /// # use tsunagi::{Error, Params, Tsunagi, WebSocket};
    /// let app = Tsunagi::new().ws("/chat/:room", |mut ws: WebSocket, room: Params<String>| async move {
    ///     ws.subscribe(&*room);
    ///     while let Some(message) = ws.recv().await? {
    ///         ws.publish(&room, &message)?;
    ///     }
    ///     Ok::<_, Error>(())
    /// });
    /// # app.build();
    /// ```
    ///
    /// Hooks run as for any route, before the connection is established.
    /// Browsers let every website connect and send along cookies, so check the
    /// `origin` header if that matters; [`Cors::origins`](crate::Cors::origins)
    /// does.
    pub fn ws<M>(self, path: &str, handler: impl Handler<kind::Socket, M, Value = ()>) -> Self {
        self.ws_with(path, handler, |options| options)
    }

    /// Adds a WebSocket with its own hooks and documentation.
    pub fn ws_with<M>(
        self,
        path: &str,
        handler: impl Handler<kind::Socket, M, Value = ()>,
        options: impl FnOnce(RouteOptions) -> RouteOptions,
    ) -> Self {
        self.define(Some(Method::GET), path, socket::upgrade(handler), true, options)
    }

    fn define(
        mut self,
        method: Option<Method>,
        path: &str,
        handler: Erased<Response>,
        is_socket: bool,
        options: impl FnOnce(RouteOptions) -> RouteOptions,
    ) -> Self {
        let options = options(RouteOptions::default());
        let mut hooks = self.route_hooks();
        hooks.extend(options.hooks);
        self.push_route(Definition {
            method,
            path: path.to_owned(),
            handler,
            origin: None,
            hooks,
            detail: options.detail,
            body_limit: options.body_limit,
            is_socket,
        });
        self
    }

    fn push_route(&mut self, mut route: Definition) {
        if route.origin.is_none() {
            route.origin = self.origin(route.handler.captures, self.routes.len());
        }
        let known = route.origin.is_some()
            && self.routes.iter().any(|other| {
                (&other.origin, &other.method, &other.path)
                    == (&route.origin, &route.method, &route.path)
            });
        if !known {
            self.routes.push(route);
        }
    }

    /// Request hooks run before routing and therefore belong to the app.
    fn route_hooks(&self) -> Vec<Hook> {
        self.hooks.iter().filter(|h| h.phase != Phase::Request).cloned().collect()
    }

    /// Runs for every request to the whole app, before a route is looked up.
    /// Returning a response skips everything else.
    pub fn on_request<M>(mut self, hook: impl Handler<kind::Hook, M, Value = Outcome>) -> Self {
        self.push(Hook { scope: Scope::Global, ..Hook::new(Phase::Request, hook) });
        self
    }

    fn push(&mut self, mut hook: Hook) {
        if hook.origin.is_none() {
            hook.origin = self.origin(hook.run.captures, self.hooks.len());
        }
        extend_hooks(&mut self.hooks, [hook]);
    }

    /// Shares a value with all handlers and hooks, which get it as
    /// [`State`](crate::State). There is one value per type.
    pub fn state<T: Send + Sync + 'static>(mut self, value: T) -> Self {
        self.state.insert(value);
        self
    }

    /// Limits the size of request bodies, in bytes. The default is 2 MiB. Only
    /// the outermost app's setting counts.
    pub fn body_limit(mut self, bytes: usize) -> Self {
        self.body_limit = Some(bytes);
        self
    }

    /// Sets the secrets for [`SignedCookies`](crate::SignedCookies). The first
    /// one signs; the others are still accepted, so that a secret can be replaced
    /// without logging everyone out.
    ///
    /// # Panics
    ///
    /// If there is no secret, or one with less than 32 bytes.
    #[track_caller]
    pub fn cookie_secrets<T: AsRef<[u8]>>(mut self, secrets: impl IntoIterator<Item = T>) -> Self {
        self.cookie_secrets.clear();
        for secret in secrets {
            assert!(secret.as_ref().len() >= 32, "a cookie secret needs at least 32 bytes");
            self.cookie_secrets.push(secret.as_ref().to_vec());
        }
        assert!(!self.cookie_secrets.is_empty(), "there must be a cookie secret");
        self
    }

    /// Adds a plugin: another instance, a function, or a ready-made one.
    pub fn plugin(self, plugin: impl Plugin) -> Self {
        plugin.apply(self)
    }

    /// Adds routes below a common prefix. Hooks added inside stay inside.
    pub fn group(self, prefix: &str, build: impl FnOnce(Self) -> Self) -> Self {
        self.merge(prefix, build(Self::new()))
    }

    /// Adds routes with common hooks, which stay inside.
    pub fn guard(self, build: impl FnOnce(Self) -> Self) -> Self {
        self.group("", build)
    }

    /// Makes the hooks added so far also apply to the instance using this one.
    pub fn as_scoped(self) -> Self {
        self.lift(Scope::Scoped)
    }

    /// Makes the hooks added so far also apply to all instances that use this
    /// one, directly or indirectly.
    pub fn as_global(self) -> Self {
        self.lift(Scope::Global)
    }

    fn lift(mut self, scope: Scope) -> Self {
        for hook in &mut self.hooks {
            if hook.scope != Scope::Global {
                hook.scope = scope;
            }
        }
        self
    }

    pub(crate) fn document(mut self, document: OpenApi) -> Self {
        self.documents.push(document);
        self
    }

    fn merge(mut self, prefix: &str, child: Self) -> Self {
        let inherited = self.route_hooks();
        for mut route in child.routes {
            let mut hooks = inherited.clone();
            extend_hooks(&mut hooks, route.hooks);
            route.hooks = hooks;
            route.path = format!("{prefix}/{}", route.path.trim_start_matches('/'));
            self.push_route(route);
        }
        for mut hook in child.hooks {
            match hook.scope {
                Scope::Local => continue,
                Scope::Scoped => hook.scope = Scope::Local,
                Scope::Global => {}
            }
            self.push(hook);
        }
        self.state.merge(child.state);
        if self.cookie_secrets.is_empty() {
            self.cookie_secrets = child.cookie_secrets;
        }
        self.documents.extend(child.documents);
        self
    }

    /// Finishes the app.
    ///
    /// # Panics
    ///
    /// If the app is inconsistent, see [`Tsunagi::try_build`].
    #[track_caller]
    pub fn build(self) -> App {
        match self.try_build() {
            Ok(app) => app,
            Err(err) => panic!("{err}"),
        }
    }

    /// Finishes the app, or reports invalid or conflicting paths, arguments
    /// whose state or derived value is never provided, and the like.
    pub fn try_build(self) -> Result<App, BuildError> {
        let mut problems = Vec::new();
        let mut router = Router::new();
        let mut collector = Collector::default();
        let mut registry = Registry::default();

        let body_limit = self.body_limit.unwrap_or(DEFAULT_BODY_LIMIT);
        let has_secret = !self.cookie_secrets.is_empty();
        let mut traced = false;
        let mut op = Operation::new(Registry::default(), &Pattern::default());
        for hook in self.hooks.iter().filter(|h| h.phase == Phase::Request) {
            (hook.run.describe)(&mut op);
            let provided = &HashSet::new();
            let checker = Checker { state: &self.state, provided, has_secret, is_socket: false };
            for need in op.needs.drain(..) {
                traced |= matches!(need, Need::Trace);
                if let Some(problem) = checker.check(need, Some(Phase::Request)) {
                    problems.push(format!("an on_request hook {problem}"));
                }
            }
        }
        // These also run for requests without a route.
        for phase in [Phase::Error, Phase::Done] {
            for hook in self.hooks.iter().filter(|h| h.phase == phase) {
                (hook.run.describe)(&mut op);
                let provided = &HashSet::new();
                let checker =
                    Checker { state: &self.state, provided, has_secret, is_socket: false };
                for need in op.needs.drain(..) {
                    traced |= matches!(need, Need::Trace);
                    if let Some(problem) = checker.check(need, Some(phase)) {
                        problems.push(format!("an on_error or on_after_response hook {problem}"));
                    }
                }
            }
        }

        for route in &self.routes {
            let method = route.method.as_ref().map_or("ALL", Method::as_str);
            let label = format!("{method} {}", route.path);
            let patterns = match Pattern::parse(&route.path) {
                Ok(patterns) => patterns,
                Err(err) => {
                    problems.push(format!("{label}: {err}"));
                    continue;
                }
            };
            for pattern in patterns {
                let mut op = Operation::new(std::mem::take(&mut registry), &pattern);
                let needs = inspect(route, &self.state, has_secret, &mut op);
                traced |= needs.trace;
                problems.extend(op.problems.drain(..).map(|p| format!("{label} {p}")));
                if !route.detail.hidden {
                    collector.add(route.method.as_ref(), &pattern, &mut op, &route.detail);
                }
                registry = op.registry;
                let compiled = Route {
                    path: pattern.to_string().into(),
                    handler: route.handler.clone(),
                    hooks: Hooks::new(&route.hooks),
                    reads_body: needs.body,
                    body_limit: route.body_limit.unwrap_or(body_limit),
                };
                let inserted = router.insert(route.method.clone(), &pattern, Arc::new(compiled));
                if let Err(err) = inserted {
                    problems.push(format!("{label}: {err}"));
                }
            }
        }
        if !problems.is_empty() {
            problems.dedup();
            return Err(BuildError(problems));
        }

        collector.schemas = registry.schemas.into_iter().collect();
        for document in &self.documents {
            document.publish(&collector);
        }
        Ok(App(Arc::new(Inner {
            router,
            document: collector.finish(),
            hooks: Arc::new(Hooks::new(&self.hooks)),
            shared: Arc::new(Shared {
                state: self.state,
                topics: Topics::default(),
                cookie_secrets: self.cookie_secrets,
                traced,
            }),
        })))
    }
}

/// What has to be done for a route.
#[derive(Default)]
struct Needs {
    body: bool,
    trace: bool,
}

impl Needs {
    fn add(&mut self, needs: &[Need]) {
        self.body |= needs.iter().any(|need| matches!(need, Need::Body));
        self.trace |= needs.iter().any(|need| matches!(need, Need::Trace));
    }
}

/// Describes a route and checks its needs.
fn inspect(route: &Definition, state: &TypeMap, has_secret: bool, op: &mut Operation) -> Needs {
    // The handler comes first because its documentation wins.
    (route.handler.describe)(op);
    let handler_needs = std::mem::take(&mut op.needs);
    let mut summary = Needs::default();
    summary.add(&handler_needs);
    if route.is_socket && !handler_needs.iter().any(|need| matches!(need, Need::Socket)) {
        op.problems.push("does not take a `WebSocket`".into());
    }

    let mut provided = HashSet::new();
    let check = |needs: Vec<Need>, phase, provided: &HashSet<TypeId>, op: &mut Operation| {
        let checker = Checker { state, provided, has_secret, is_socket: route.is_socket };
        for need in needs {
            if let Some(problem) = checker.check(need, phase) {
                op.problems.push(problem);
            }
        }
    };
    let mut visit = |phase: Phase, provided: &mut HashSet<TypeId>, op: &mut Operation| {
        for hook in route.hooks.iter().filter(|h| h.phase == phase) {
            (hook.run.describe)(op);
            let needs = std::mem::take(&mut op.needs);
            summary.add(&needs);
            check(needs, Some(phase), provided, op);
            provided.extend(op.provides.drain(..));
        }
    };
    visit(Phase::Transform, &mut provided, op);
    // A `before_handle` hook may answer before later ones resolve anything, so
    // what runs after the handler can only rely on `derive`.
    let mut certain = provided.clone();
    visit(Phase::Before, &mut provided, op);
    for phase in [Phase::After, Phase::Map] {
        visit(phase, &mut certain, op);
    }
    for phase in [Phase::Error, Phase::Done] {
        visit(phase, &mut HashSet::new(), op);
    }
    check(handler_needs, None, &provided, op);
    summary
}

struct Checker<'a> {
    state: &'a TypeMap,
    provided: &'a HashSet<TypeId>,
    has_secret: bool,
    is_socket: bool,
}

impl Checker<'_> {
    /// `phase: None` is the handler.
    fn check(&self, need: Need, phase: Option<Phase>) -> Option<String> {
        match need {
            Need::State(id, name) if !self.state.contains(id) => {
                Some(format!("needs `State<{name}>`, but the app has no such state"))
            }
            Need::Derived(id, name) if !self.provided.contains(&id) => Some(match phase {
                Some(Phase::After | Phase::Map | Phase::Error | Phase::Done) => format!(
                    "needs `Derived<{name}>` in a hook that may run without it; use `Option<Derived<_>>`"
                ),
                _ => format!("needs `Derived<{name}>`, but nothing derives it before"),
            }),
            Need::Body if phase == Some(Phase::Request) => {
                Some("needs the body, which is not read yet".into())
            }
            Need::Socket if phase.is_some() || !self.is_socket => {
                Some("takes a `WebSocket`, which only handlers added with `ws` can".into())
            }
            Need::CookieSecret if !self.has_secret => {
                Some("needs `SignedCookies`, but there are no cookie_secrets".into())
            }
            Need::Response if phase != Some(Phase::Map) => {
                Some("takes the `Response`, which only map_response hooks can".into())
            }
            Need::Error if phase != Some(Phase::Error) => {
                Some("takes the `Error`, which only on_error hooks can".into())
            }
            _ => None,
        }
    }
}

/// Everything found wrong with an app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildError(Vec<String>);

impl fmt::Display for BuildError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("invalid app:")?;
        self.0.iter().try_for_each(|problem| write!(f, "\n- {problem}"))
    }
}

impl std::error::Error for BuildError {}

/// Hooks sorted by phase.
struct Hooks {
    request: Vec<Erased<Outcome>>,
    transform: Vec<Erased<Outcome>>,
    before: Vec<Erased<Outcome>>,
    after: Vec<Erased<Outcome>>,
    map: Vec<Erased<Outcome>>,
    error: Vec<Erased<Outcome>>,
    done: Vec<Erased<Outcome>>,
}

impl Hooks {
    fn new(hooks: &[Hook]) -> Self {
        let pick =
            |phase| hooks.iter().filter(|h| h.phase == phase).map(|h| h.run.clone()).collect();
        Self {
            request: pick(Phase::Request),
            transform: pick(Phase::Transform),
            before: pick(Phase::Before),
            after: pick(Phase::After),
            map: pick(Phase::Map),
            error: pick(Phase::Error),
            done: pick(Phase::Done),
        }
    }
}

struct Route {
    path: Arc<str>,
    handler: Erased<Response>,
    hooks: Hooks,
    reads_body: bool,
    body_limit: usize,
}

/// A finished app. Cheap to clone.
#[derive(Clone)]
pub struct App(Arc<Inner>);

struct Inner {
    router: Router<Route>,
    /// Those of the outermost instance, for requests without a route.
    hooks: Arc<Hooks>,
    shared: Arc<Shared>,
    /// Paths and schemas of the OpenAPI document.
    document: Value,
}

/// Runs hooks until one answers.
async fn first_response(
    hooks: &[Erased<Outcome>],
    ctx: &mut Context,
) -> Result<Option<Response>, Error> {
    for hook in hooks {
        match hook.run(ctx).await? {
            Outcome::Continue => {}
            Outcome::Respond(response) => return Ok(Some(response)),
            Outcome::Insert(id, value) => ctx.insert_dyn(id, value),
        }
    }
    Ok(None)
}

impl Route {
    async fn run(&self, ctx: &mut Context) -> Result<Response, Error> {
        ctx.body_limit = self.body_limit;
        if self.reads_body {
            ctx.begin_stage(Stage::Body);
            ctx.read_body().await?;
        }
        ctx.begin_stage(Stage::Transform);
        first_response(&self.hooks.transform, ctx).await?;
        ctx.begin_stage(Stage::Validation);
        (self.handler.prepare)(ctx)?;
        ctx.begin_stage(Stage::BeforeHandle);
        let mut response = match first_response(&self.hooks.before, ctx).await? {
            Some(response) => response,
            None => {
                ctx.begin_stage(Stage::Handle);
                self.handler.run(ctx).await?
            }
        };
        ctx.begin_stage(Stage::AfterHandle);
        for hook in &self.hooks.after {
            if let Outcome::Respond(replacement) = hook.run(ctx).await? {
                response = replacement;
            }
        }
        ctx.begin_stage(Stage::MapResponse);
        for hook in &self.hooks.map {
            ctx.response = Some(response);
            match hook.run(ctx).await? {
                Outcome::Respond(mapped) => response = mapped,
                _ => unreachable!("map_response hooks always respond"),
            }
        }
        Ok(response)
    }
}

impl App {
    pub(crate) fn document(&self) -> &Value {
        &self.0.document
    }

    /// Answers a request directly, without a server. Useful in tests.
    ///
    /// ```
    /// # use tsunagi::{Request, Tsunagi};
    /// # #[tokio::main(flavor = "current_thread")] async fn main() {
    /// let app = Tsunagi::new().get("/", || "hi").build();
    /// let response = app.handle(Request::get("/").body("").unwrap()).await;
    /// assert_eq!(response.into_body().text().await.unwrap(), "hi");
    /// # }
    /// ```
    pub fn handle<B: Into<RequestBody>>(
        &self,
        request: http::Request<B>,
    ) -> impl Future<Output = Response> + Send + use<B> {
        let (parts, body) = request.into_parts();
        let ctx = Context::new(parts, body.into(), self.0.shared.clone());
        let span = tracing::info_span!("request", method = %ctx.method(), path = ctx.uri().path());
        respond(self.0.clone(), ctx).instrument(span)
    }
}

async fn respond(app: Arc<Inner>, mut ctx: Context) -> Response {
    let mut route = None;
    let result = match first_response(&app.hooks.request, &mut ctx).await {
        Ok(Some(response)) => Ok(response),
        Ok(None) => match app.router.find(ctx.method(), ctx.uri().path()) {
            Ok(found) => {
                ctx.params = found.params;
                ctx.route = Some(found.value.path.clone());
                let run = route.insert(found.value).run(&mut ctx);
                // Without this, a panic would cut off the connection.
                AssertUnwindSafe(run)
                    .catch_unwind()
                    .await
                    .unwrap_or_else(|_| Err(Error::internal("a handler or hook panicked")))
            }
            Err(err) => Err(err),
        },
        Err(err) => Err(err),
    };
    let hooks = route.as_ref().map_or(&*app.hooks, |route| &route.hooks);
    let mut response = match result {
        Ok(response) => response,
        Err(err) => {
            ctx.begin_stage(Stage::Error);
            handle_error(err, &hooks.error, &mut ctx).await
        }
    };

    if let Err(err) = apply_changes(&mut ctx, &mut response) {
        log(&err, &ctx);
        response = err.render();
    }
    let status = response.status();
    if status.is_informational()
        || [StatusCode::NO_CONTENT, StatusCode::NOT_MODIFIED].contains(&status)
    {
        // These end after the headers; HTTP/2 clients reject anything else.
        *response.body_mut() = ResponseBody::empty();
        if status != StatusCode::NOT_MODIFIED {
            response.headers_mut().remove(http::header::CONTENT_LENGTH);
        }
    } else if ctx.method() == Method::HEAD {
        response = strip_body(response);
    }
    if let Some(connection) = &ctx.connection
        && response.extensions_mut().remove::<Endless>().is_some()
    {
        let shutdown = connection.shutdown.clone();
        response = response.map(|body| body.until(shutdown));
    }
    ctx.begin_stage(Stage::Send);
    if hooks.done.is_empty() {
        return response;
    }
    let shared = app.hooks.clone();
    let runtime = tokio::runtime::Handle::current();
    let tasks = ctx.connection.as_ref().map(|connection| connection.tasks.clone());
    response.map(|body| {
        body.on_drop(move || {
            let run = async move {
                if let Some(trace) = &mut ctx.trace {
                    trace.finish();
                }
                let hooks = route.as_ref().map_or(&*shared, |route| &route.hooks);
                for hook in &hooks.done {
                    if let Err(err) = hook.run(&mut ctx).await {
                        log(&err, &ctx);
                    }
                }
            };
            match tasks {
                Some(tasks) => tasks.spawn_on(run, &runtime),
                None => runtime.spawn(run),
            };
        })
    })
}

fn apply_changes(ctx: &mut Context, response: &mut Response) -> Result<(), Error> {
    if let Some(set) = &ctx.set {
        set.apply(response)?;
    }
    if let Some(cookies) = &ctx.cookies {
        cookies.apply(response)?;
    }
    Ok(())
}

async fn handle_error(error: Error, hooks: &[Erased<Outcome>], ctx: &mut Context) -> Response {
    log(&error, ctx);
    for hook in hooks {
        ctx.error = Some(error.clone());
        match hook.run(ctx).await {
            Ok(Outcome::Respond(mut response)) => {
                // `Some("oops")` should not turn an error into a success.
                if response.status() == StatusCode::OK {
                    *response.status_mut() = error.status();
                }
                return response;
            }
            Ok(_) => {}
            Err(err) => tracing::warn!("an on_error hook failed: {err}"),
        }
    }
    error.render()
}

fn log(error: &Error, ctx: &Context) {
    if error.code() == ErrorCode::Internal {
        tracing::error!(route = ctx.route(), "{error}");
    }
}

/// Answers a HEAD request like GET, but without the content.
fn strip_body(response: Response) -> Response {
    use http_body::Body;
    let (mut parts, body) = response.into_parts();
    if let Some(length) = body.size_hint().exact()
        && length > 0
    {
        parts.headers.entry(http::header::CONTENT_LENGTH).or_insert(length.into());
    }
    Response::from_parts(parts, ResponseBody::empty())
}
