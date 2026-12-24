use axum::Router;
use tokio::{net::TcpListener, task::JoinHandle};
use url::Url;

use super::http::LOOPBACK;

/// A loopback HTTP server that a recording ERM forwards to.
pub struct Upstream {
    pub url: Url,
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
        let server = tokio::spawn(async move {
            axum::serve(listener, app)
                .await
                .expect("serve the upstream");
        });
        Upstream { url, server }
    }
}

impl Drop for Upstream {
    fn drop(&mut self) {
        self.server.abort();
    }
}
