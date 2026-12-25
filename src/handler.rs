use std::{
    any::{Any, TypeId},
    pin::Pin,
    sync::Arc,
};

use crate::{Context, Derived, Error, Extract, IntoResponse, Operation, Response};

/// What a hook wants to happen next.
pub enum Outcome {
    /// Nothing special.
    Continue,
    /// Answer with this.
    Respond(Response),
    /// Remember a derived value.
    Insert(TypeId, Box<dyn Any + Send + Sync>),
}

/// Return types of hooks that may answer the request.
///
/// `()` continues. An `Option` answers if it is `Some`. A `Result` fails the
/// request if it is `Err`.
pub trait IntoOutcome: Send + 'static {
    /// The response to answer with, if any.
    fn into_outcome(self) -> Result<Option<Response>, Error>;
}

impl IntoOutcome for () {
    fn into_outcome(self) -> Result<Option<Response>, Error> {
        Ok(None)
    }
}

impl<T: IntoResponse> IntoOutcome for Option<T> {
    fn into_outcome(self) -> Result<Option<Response>, Error> {
        self.map(IntoResponse::into_response).transpose()
    }
}

impl<T: IntoOutcome, E: Into<Error> + Send + 'static> IntoOutcome for Result<T, E> {
    fn into_outcome(self) -> Result<Option<Response>, Error> {
        self.map_err(Into::into)?.into_outcome()
    }
}

/// Kinds of functions, telling which return types they may have.
pub mod kind {
    /// Returns a response.
    pub enum Route {}
    /// Returns the response to use instead.
    pub enum Map {}
    /// Talks over a WebSocket and returns when it is done.
    pub enum Socket {}
    /// May return a response.
    pub enum Hook {}
    /// Returns nothing, but may fail.
    pub enum Effect {}
    /// Returns a value to derive.
    pub enum Derive {}
    /// Returns a value to derive, or fails.
    pub enum Resolve {}
}

/// A return type that is allowed for the kind of function `K`.
pub trait Convert<K>: Send + 'static {
    /// What the pipeline works with.
    type Value: Send + 'static;
    /// Converts the returned value.
    fn convert(self) -> Result<Self::Value, Error>;
    /// Documents the returned value.
    fn describe(op: &mut Operation) {
        let _ = op;
    }
}

impl<T: IntoResponse> Convert<kind::Route> for T {
    type Value = Response;
    fn convert(self) -> Result<Response, Error> {
        self.into_response()
    }
    fn describe(op: &mut Operation) {
        T::describe(op);
    }
}

impl<T: IntoResponse> Convert<kind::Map> for T {
    type Value = Outcome;
    fn convert(self) -> Result<Outcome, Error> {
        self.into_response().map(Outcome::Respond)
    }
}

impl<T: IntoOutcome> Convert<kind::Hook> for T {
    type Value = Outcome;
    fn convert(self) -> Result<Outcome, Error> {
        Ok(self.into_outcome()?.map_or(Outcome::Continue, Outcome::Respond))
    }
}

impl Convert<kind::Socket> for () {
    type Value = ();
    fn convert(self) -> Result<(), Error> {
        Ok(())
    }
}

impl<E: Into<Error> + Send + 'static> Convert<kind::Socket> for Result<(), E> {
    type Value = ();
    fn convert(self) -> Result<(), Error> {
        self.map_err(Into::into)
    }
}

impl Convert<kind::Effect> for () {
    type Value = Outcome;
    fn convert(self) -> Result<Outcome, Error> {
        Ok(Outcome::Continue)
    }
}

impl<E: Into<Error> + Send + 'static> Convert<kind::Effect> for Result<(), E> {
    type Value = Outcome;
    fn convert(self) -> Result<Outcome, Error> {
        self.map_err(Into::into).map(|()| Outcome::Continue)
    }
}

fn insert<T: Clone + Send + Sync + 'static>(value: T) -> Outcome {
    Outcome::Insert(TypeId::of::<Derived<T>>(), Box::new(Derived(value)))
}

impl<T: Clone + Send + Sync + 'static> Convert<kind::Derive> for T {
    type Value = Outcome;
    fn convert(self) -> Result<Outcome, Error> {
        Ok(insert(self))
    }
    fn describe(op: &mut Operation) {
        op.provide::<T>();
    }
}

impl<T, E> Convert<kind::Resolve> for Result<T, E>
where
    T: Clone + Send + Sync + 'static,
    E: Into<Error> + Send + 'static,
{
    type Value = Outcome;
    fn convert(self) -> Result<Outcome, Error> {
        self.map(insert).map_err(Into::into)
    }
    fn describe(op: &mut Operation) {
        op.provide::<T>();
    }
}

type BoxFuture<T> = Pin<Box<dyn Future<Output = T> + Send>>;

/// The result of calling a function: there already, or on its way.
pub enum Step<T> {
    /// From a synchronous function.
    Ready(Result<T, Error>),
    /// From an asynchronous function.
    Pending(BoxFuture<Result<T, Error>>),
}

/// A function usable as a route handler or hook, depending on `K`.
///
/// Implemented for synchronous and asynchronous functions and closures with up
/// to eight [`Extract`] arguments. `M` only helps the compiler to tell these
/// apart.
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot be used here",
    label = "not a valid handler or hook",
    note = "every argument must implement `Extract`, and the return type must fit: a response for \
            routes, `()`, `Option<response>` or a `Result` of those for hooks",
    note = "types become responses with `#[tsunagi::model]`"
)]
pub trait Handler<K, M>: Send + Sync + 'static {
    /// What the pipeline gets.
    type Value: Send + 'static;
    /// Describes arguments and return type.
    fn describe(op: &mut Operation);
    /// Checks the input for all arguments.
    fn prepare(ctx: &mut Context) -> Result<(), Error>;
    /// Extracts the arguments and calls the function.
    fn call(&self, ctx: &mut Context) -> Result<Step<Self::Value>, Error>;
}

/// Marks synchronous functions.
pub enum Sync_ {}
/// Marks asynchronous functions.
pub enum Async_ {}

macro_rules! handler {
    ($($arg:ident)*) => {
        #[allow(non_snake_case, unused_variables)]
        impl<Fun, K, Out, $($arg,)*> Handler<K, (Sync_, Out, $($arg,)*)> for Fun
        where
            Fun: Fn($($arg),*) -> Out + Send + Sync + 'static,
            Out: Convert<K>,
            $($arg: Extract,)*
        {
            type Value = Out::Value;
            fn describe(op: &mut Operation) {
                $($arg::describe(op);)*
                Out::describe(op);
            }
            fn prepare(ctx: &mut Context) -> Result<(), Error> {
                $($arg::prepare(ctx)?;)*
                Ok(())
            }
            fn call(&self, ctx: &mut Context) -> Result<Step<Self::Value>, Error> {
                $(let $arg = $arg::extract(ctx)?;)*
                Ok(Step::Ready(self($($arg),*).convert()))
            }
        }

        #[allow(non_snake_case, unused_variables)]
        impl<Fun, K, Fut, $($arg,)*> Handler<K, (Async_, Fut, $($arg,)*)> for Fun
        where
            Fun: Fn($($arg),*) -> Fut + Send + Sync + 'static,
            Fut: Future<Output: Convert<K>> + Send + 'static,
            $($arg: Extract,)*
        {
            type Value = <Fut::Output as Convert<K>>::Value;
            fn describe(op: &mut Operation) {
                $($arg::describe(op);)*
                <Fut::Output as Convert<K>>::describe(op);
            }
            fn prepare(ctx: &mut Context) -> Result<(), Error> {
                $($arg::prepare(ctx)?;)*
                Ok(())
            }
            fn call(&self, ctx: &mut Context) -> Result<Step<Self::Value>, Error> {
                $(let $arg = $arg::extract(ctx)?;)*
                let future = self($($arg),*);
                Ok(Step::Pending(Box::pin(async move { future.await.convert() })))
            }
        }
    };
}
handler!();
handler!(A);
handler!(A B);
handler!(A B C);
handler!(A B C D);
handler!(A B C D E);
handler!(A B C D E F);
handler!(A B C D E F G);
handler!(A B C D E F G H);

pub(crate) type Call<T> = dyn Fn(&mut Context) -> Result<Step<T>, Error> + Send + Sync;

/// A handler with its type erased.
pub(crate) struct Erased<T> {
    pub(crate) call: Arc<Call<T>>,
    pub(crate) prepare: fn(&mut Context) -> Result<(), Error>,
    pub(crate) describe: fn(&mut Operation),
    /// Whether the function carries values, which may differ between instances.
    pub(crate) captures: bool,
}

impl<T> Clone for Erased<T> {
    fn clone(&self) -> Self {
        Self {
            call: self.call.clone(),
            prepare: self.prepare,
            describe: self.describe,
            captures: self.captures,
        }
    }
}

impl<T: 'static> Erased<T> {
    pub(crate) fn new<K, M, H: Handler<K, M, Value = T>>(handler: H) -> Self {
        Self {
            call: Arc::new(move |ctx| handler.call(ctx)),
            prepare: H::prepare,
            describe: H::describe,
            captures: size_of::<H>() > 0,
        }
    }

    pub(crate) async fn run(&self, ctx: &mut Context) -> Result<T, Error> {
        match (self.call)(ctx)? {
            Step::Ready(result) => result,
            Step::Pending(future) => future.await,
        }
    }
}
