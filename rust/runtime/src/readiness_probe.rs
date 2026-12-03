//! Probe only the local web readiness endpoint for essential-container admission.

use bytes::Bytes;
use http_body_util::{BodyExt, Empty, Limited};
use hyper::{Request, StatusCode, client::conn::http1};
use hyper_util::rt::TokioIo;
use std::{io, net::SocketAddr, time::Duration};
use tokio::{net::TcpStream, task::JoinHandle, time::timeout};

const BUDGET: Duration = Duration::from_secs(3);

struct Driver(JoinHandle<Result<(), hyper::Error>>);

impl Drop for Driver {
    /// Close the one-shot connection even if the header or body deadline expires.
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Report readiness only after the real loopback endpoint returns its exact success body.
pub(super) async fn check(target: &str) -> io::Result<()> {
    let address: SocketAddr = target.parse().map_err(|_| invalid_target())?;
    // use direct numeric loopback addresses without DNS or proxy environment
    if !address.ip().is_loopback() || address.port() == 0 {
        return Err(invalid_target());
    }
    match timeout(BUDGET, exchange(address)).await {
        Ok(Some(())) => Ok(()),
        _ => Err(io::Error::other("web readiness probe unsuccessful")),
    }
}

/// Keep the single health exchange independent of scheduler state and credentials.
async fn exchange(address: SocketAddr) -> Option<()> {
    let socket = TcpStream::connect(address).await.ok()?;
    let (mut sender, connection) = http1::handshake(TokioIo::new(socket)).await.ok()?;
    let _driver = Driver(tokio::spawn(connection));
    let request = Request::builder()
        .method("GET")
        .uri("/readyz")
        .header("Host", address.to_string())
        .header("Connection", "close")
        .body(Empty::<Bytes>::new())
        .ok()?;
    let response = sender.send_request(request).await.ok()?;
    // redirects and other successful status codes are not this readiness contract
    if response.status() != StatusCode::OK {
        return None;
    }
    let body = Limited::new(response.into_body(), 5)
        .collect()
        .await
        .ok()?
        .to_bytes();
    (body == b"ready"[..]).then_some(())
}

/// Keep command validation errors free of supplied endpoint details.
fn invalid_target() -> io::Error {
    io::Error::other("expected a numeric loopback readiness target")
}
