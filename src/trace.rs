use std::time::{Duration, Instant};

use crate::{Context, Error, Extract, Operation, Plugin, Set, Tsunagi, openapi::Need};

/// A part of handling a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Stage {
    /// The `on_request` hooks and routing.
    Request,
    /// Receiving the body.
    Body,
    /// The `on_transform` and `derive` hooks.
    Transform,
    /// Parsing and checking the input.
    Validation,
    /// The `on_before_handle` and `resolve` hooks.
    BeforeHandle,
    /// The handler.
    Handle,
    /// The `on_after_handle` hooks.
    AfterHandle,
    /// The `map_response` hooks.
    MapResponse,
    /// The `on_error` hooks.
    Error,
    /// Sending the response.
    Send,
}

impl Stage {
    /// The name in snake case.
    pub fn name(self) -> &'static str {
        match self {
            Self::Request => "request",
            Self::Body => "body",
            Self::Transform => "transform",
            Self::Validation => "validation",
            Self::BeforeHandle => "before_handle",
            Self::Handle => "handle",
            Self::AfterHandle => "after_handle",
            Self::MapResponse => "map_response",
            Self::Error => "error",
            Self::Send => "send",
        }
    }
}

/// How long the stages of a request took so far.
///
/// ```
/// # use tsunagi::{Trace, Tsunagi, Uri};
/// let app = Tsunagi::new()
///     .on_after_response(|uri: Uri, trace: Trace| println!("{uri} took {:?}", trace.total()))
///     .get("/", || "hi");
/// ```
#[derive(Debug, Clone)]
pub struct Trace {
    start: Instant,
    last: Instant,
    current: Stage,
    stages: Vec<(Stage, Duration)>,
}

impl Trace {
    pub(crate) fn start() -> Self {
        let now = Instant::now();
        Self { start: now, last: now, current: Stage::Request, stages: Vec::with_capacity(10) }
    }

    /// Ends the current stage and begins `stage`.
    pub(crate) fn begin(&mut self, stage: Stage) {
        let now = Instant::now();
        self.stages.push((self.current, now - self.last));
        self.current = stage;
        self.last = now;
    }

    /// Ends the last stage.
    pub(crate) fn finish(&mut self) {
        self.stages.push((self.current, self.last.elapsed()));
    }

    /// The finished stages in order.
    pub fn stages(&self) -> &[(Stage, Duration)] {
        &self.stages
    }

    /// The time since the request arrived.
    pub fn total(&self) -> Duration {
        self.start.elapsed()
    }
}

impl Extract for Trace {
    fn describe(op: &mut Operation) {
        op.need(Need::Trace);
    }
    fn extract(ctx: &mut Context) -> Result<Self, Error> {
        ctx.trace.clone().ok_or_else(|| Error::internal("tracing is not enabled"))
    }
}

/// Shows the timings of the routes added after it in the developer tools of the
/// browser, through the `server-timing` header.
///
/// This tells everyone how long things take, so consider it for development
/// only.
#[derive(Debug, Clone, Copy, Default)]
pub struct ServerTiming;

impl Plugin for ServerTiming {
    fn apply(self, app: Tsunagi) -> Tsunagi {
        app.on_after_handle(|trace: Trace, set: Set| {
            let millis = |time: Duration| time.as_secs_f64() * 1000.0;
            let mut entries: Vec<_> = trace
                .stages()
                .iter()
                .map(|(stage, time)| format!("{};dur={:.3}", stage.name(), millis(*time)))
                .collect();
            entries.push(format!("total;dur={:.3}", millis(trace.total())));
            set.header("server-timing", entries.join(", "));
        })
    }
}
