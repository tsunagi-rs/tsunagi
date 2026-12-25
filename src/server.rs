use std::{convert::Infallible, io, time::Duration};

use hyper::{body::Incoming, service::service_fn};
use hyper_util::{
    rt::{TokioExecutor, TokioIo},
    server::{conn::auto::Builder, graceful::GracefulShutdown},
};
use tokio::net::{TcpListener, ToSocketAddrs};

use crate::{App, RequestBody, Tsunagi};

impl Tsunagi {
    /// Builds the app and serves it on `addr`, like `"127.0.0.1:3000"`.
    pub async fn listen(self, addr: impl ToSocketAddrs) -> io::Result<()> {
        let app = self.try_build().map_err(io::Error::other)?;
        app.serve(TcpListener::bind(addr).await?, std::future::pending()).await
    }
}

impl App {
    /// Serves the app until `shutdown` completes, then waits for open requests
    /// to finish.
    pub async fn serve(
        self,
        listener: TcpListener,
        shutdown: impl Future<Output = ()>,
    ) -> io::Result<()> {
        tracing::info!(addr = %listener.local_addr()?, "listening");
        let server = Builder::new(TokioExecutor::new());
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
        graceful.shutdown().await;
        Ok(())
    }
}
