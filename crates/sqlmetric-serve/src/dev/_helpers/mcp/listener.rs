//! Accepting HTTP connections for `sqlmetric serve`, over TLS when it has an identity.

use std::sync::Arc;

use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper_util::rt::{TokioIo, TokioTimer};
use pgwire::tokio::tokio_rustls::TlsAcceptor;
use tokio::net::{TcpListener, TcpStream};
use tokio::time::timeout;

use crate::dev::_helpers::mcp::routes::{HttpService, routed};
use crate::dev::constants::ACCEPT_RETRY;
use crate::dev::constants::HEADER_READ_TIMEOUT;

/// Answers each HTTP/1.1 connection `listener` accepts with `service`, after a TLS handshake through `tls` when given, until the process stops. A connection that fails its handshake or breaks off is dropped alone.
pub(crate) async fn accept_http(
    listener: TcpListener,
    tls: Option<TlsAcceptor>,
    service: Arc<HttpService>,
) {
    loop {
        match listener.accept().await {
            Ok((socket, _)) => {
                let (tls, service) = (tls.clone(), Arc::clone(&service));
                tokio::spawn(async move { connection(socket, tls, service).await });
            }
            Err(_) => tokio::time::sleep(ACCEPT_RETRY).await,
        }
    }
}

/// Serves the requests of one connection, `socket`, with `service`.
async fn connection(socket: TcpStream, tls: Option<TlsAcceptor>, service: Arc<HttpService>) {
    let answer = service_fn(move |request| routed(Arc::clone(&service), request));
    let mut builder = http1::Builder::new();
    builder
        .timer(TokioTimer::new())
        .header_read_timeout(HEADER_READ_TIMEOUT);
    let _closed = match tls {
        Some(acceptor) => match timeout(HEADER_READ_TIMEOUT, acceptor.accept(socket)).await {
            Ok(Ok(stream)) => builder.serve_connection(TokioIo::new(stream), answer).await,
            Ok(Err(_)) | Err(_) => return,
        },
        None => builder.serve_connection(TokioIo::new(socket), answer).await,
    };
}
