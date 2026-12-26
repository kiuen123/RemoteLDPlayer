pub mod api;
pub mod app;
pub mod auth;
pub mod config;
pub mod db;
pub mod error;
#[cfg(debug_assertions)]
pub mod fake;
pub mod hub;
pub mod input;
pub mod ldplayer;
pub mod lease;
pub mod macros;
pub mod media;
pub mod protocol;
pub mod queue;
pub mod ws;

use std::{net::SocketAddr, sync::Arc};

use axum::serve::ListenerExt;
use tokio::net::TcpListener;

/// Serves until `stop` completes, then closes all sockets and restores the windows. Also ends, with
/// an error, when the background work does: whoever keeps the agent running then starts it again.
pub async fn serve(
    app: Arc<app::App>,
    listener: TcpListener,
    stop: impl Future<Output = ()> + Send + 'static,
) -> std::io::Result<()> {
    let mut background = tokio::spawn(app.clone().background());
    let router = api::router(app.clone()).into_make_service_with_connect_info::<SocketAddr>();
    let listener = listener.tap_io(|tcp| {
        let _ = tcp.set_nodelay(true);
    });
    let result = tokio::select! {
        r = async { axum::serve(listener, router).await } => r,
        () = stop => Ok(()),
        ended = &mut background => {
            Err(std::io::Error::other(format!("the background work ended: {ended:?}")))
        }
    };
    background.abort();
    app.shutdown();
    // Give the clients their close frames.
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    result
}
