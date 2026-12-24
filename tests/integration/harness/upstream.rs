use axum::Router;
use tokio::{net::TcpListener, sync::oneshot, task::JoinHandle};
use url::Url;

use super::http::LOOPBACK;

/// A loopback HTTP server that a recording ERM forwards to.
pub struct Upstream {
    pub url: Url,
    shutdown: Option<oneshot::Sender<()>>,
    server: JoinHandle<()>,
}

impl Upstream {
    /// Serves `app` on a free loopback port.
    pub async fn serve(app: Router) -> Upstream {
        let listener = TcpListener::bind((LOOPBACK, 0))
            .await
            .expect("bind the upstream");
        let address = listener.local_addr().expect("read the upstream address");
        let url = Url::parse(&format!("http://{address}")).expect("build the upstream URL");
        let (shutdown, shutting_down) = oneshot::channel();
        let server = tokio::spawn(async move {
            axum::serve(listener, app)
                .with_graceful_shutdown(async {
                    // A dropped sender shuts down too.
                    let _ = shutting_down.await;
                })
                .await
                .expect("serve the upstream");
        });
        Upstream {
            url,
            shutdown: Some(shutdown),
            server,
        }
    }

    /// Stops accepting connections, then waits for open ones to close.
    pub async fn stop(&mut self) {
        let Some(shutdown) = self.shutdown.take() else {
            return;
        };
        let _ = shutdown.send(());
        (&mut self.server).await.expect("the upstream panicked");
    }
}

impl Drop for Upstream {
    fn drop(&mut self) {
        self.server.abort();
    }
}
