//! The gateway's route served on a real socket.

use std::net::SocketAddr;

use axum::Router;
use tokio::net::TcpListener;

use crate::PATH;
use crate::gateway::Gateway;

/// The `ws://` URL of `gateway`'s route, served on a port of `127.0.0.1` until the test ends,
/// with each request's peer address, as the HTTP adapter's server hands it.
pub(crate) async fn serve(gateway: &Gateway) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}{PATH}", listener.local_addr().unwrap());
    let app = Router::new().route(PATH, gateway.route());
    let peers = app.into_make_service_with_connect_info::<SocketAddr>();
    tokio::spawn(async move { axum::serve(listener, peers).await });
    url
}
