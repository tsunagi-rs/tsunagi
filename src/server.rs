use std::{convert::Infallible, io, time::Duration};

use hyper::{body::Incoming, service::service_fn};
use hyper_util::{
    rt::{TokioExecutor, TokioIo, TokioTimer},
    server::{conn::auto::Builder, graceful::GracefulShutdown},
};
use tokio::net::{TcpListener, ToSocketAddrs};

use crate::{App, RequestBody, Tsunagi};

/// How long a client may take to send the request line and headers.
const HEADER_TIMEOUT: Duration = Duration::from_secs(30);
/// How long open requests may take to finish once the server shuts down.
const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(30);

impl Tsunagi {
    /// Builds the app and serves it on `addr`, like `"127.0.0.1:3000"`.
    pub async fn listen(self, addr: impl ToSocketAddrs) -> io::Result<()> {
        let app = self.try_build().map_err(io::Error::other)?;
        app.serve(TcpListener::bind(addr).await?, std::future::pending()).await
    }
}

impl App {
    /// Serves the app until `shutdown` completes, then waits for open requests
    /// and `on_after_response` hooks to finish, for up to 30 seconds.
    pub async fn serve(
        self,
        listener: TcpListener,
        shutdown: impl Future<Output = ()>,
    ) -> io::Result<()> {
        tracing::info!(addr = %listener.local_addr()?, "listening");
        let mut server = Builder::new(TokioExecutor::new());
        server.http1().timer(TokioTimer::new()).header_read_timeout(HEADER_TIMEOUT);
        server.http2().timer(TokioTimer::new()).keep_alive_interval(HEADER_TIMEOUT);
        let graceful = GracefulShutdown::new();
        let mut shutdown = std::pin::pin!(shutdown);
        loop {
            let (stream, remote) = tokio::select! {
                accepted = listener.accept() => match accepted {
                    Ok(connection) => connection,
                    Err(err) => {
                        // Usually a client that went away, or too many open files.
                        tracing::warn!("could not accept a connection: {err}");
                        tokio::time::sleep(Duration::from_millis(50)).await;
                        continue;
                    }
                },
                () = &mut shutdown => break,
            };
            let _ = stream.set_nodelay(true);
            let app = self.clone();
            let service = service_fn(move |mut request: http::Request<Incoming>| {
                let app = app.clone();
                async move {
                    request.extensions_mut().insert(remote);
                    Ok::<_, Infallible>(app.handle(request.map(RequestBody::incoming)).await)
                }
            });
            let connection = server.serve_connection(TokioIo::new(stream), service).into_owned();
            let connection = graceful.watch(connection);
            tokio::spawn(async move {
                if let Err(err) = connection.await {
                    tracing::debug!("connection failed: {err}");
                }
            });
        }
        drop(listener);
        let finish = async {
            graceful.shutdown().await;
            self.tasks().close();
            self.tasks().wait().await;
        };
        if tokio::time::timeout(SHUTDOWN_TIMEOUT, finish).await.is_err() {
            tracing::warn!("shut down with requests still open");
        }
        Ok(())
    }
}
