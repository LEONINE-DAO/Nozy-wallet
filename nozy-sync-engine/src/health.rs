//! Loopback HTTP `GET /health` for operators and a TLS edge.

use std::net::SocketAddr;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tracing::info;

use crate::error::IndexerResult;
use crate::serve::ServeState;

pub async fn run_health(addr: SocketAddr, state: ServeState) -> IndexerResult<()> {
    let listener = TcpListener::bind(addr).await?;
    info!(%addr, "GET /health listening");
    loop {
        let (socket, _) = listener.accept().await?;
        let state = state.clone();
        tokio::spawn(async move {
            let _ = handle_one(socket, state).await;
        });
    }
}

async fn handle_one(mut socket: TcpStream, state: ServeState) {
    let mut buf = [0u8; 1024];
    let n = match tokio::time::timeout(Duration::from_secs(2), socket.read(&mut buf)).await {
        Ok(Ok(n)) if n > 0 => n,
        _ => return,
    };
    let head = String::from_utf8_lossy(&buf[..n]);
    let line = head.lines().next().unwrap_or("");
    let (status, body) = if line.starts_with("GET /health") {
        state.health_json().await
    } else {
        (404, serde_json::json!({"status": "not_found"}).to_string())
    };
    let reason = match status {
        200 => "OK",
        503 => "Service Unavailable",
        _ => "Not Found",
    };
    let resp = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    let _ = socket.write_all(resp.as_bytes()).await;
}
