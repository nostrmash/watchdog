//! The probe HTTP client: pinned DNS, no redirects, no proxy, bounded bodies.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use rustls::pki_types::ServerName;
use rustls::ClientConfig;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use watchdog_engine::{
    ConnectRequest, HttpClient, PrimalSocket, ProbeRequest, ProbeResponse, RelayPublication,
    RelaySubscription,
};

use crate::{net, tls};

pub struct ReqwestClient;

/// Resolves the destination under the same rules as an HTTP probe and
/// returns the address with what is left of the request's time.
async fn pinned(
    request: &ConnectRequest,
) -> Result<(std::net::SocketAddr, std::time::Duration), String> {
    let started = std::time::Instant::now();
    let address = net::resolve_pinned(
        &request.host,
        request.port,
        request.allow_private,
        request.timeout,
    )
    .await?;
    let remaining = request.timeout.saturating_sub(started.elapsed());
    if remaining.is_zero() {
        return Err("probe_timeout".to_string());
    }
    Ok((address, remaining))
}

impl HttpClient for ReqwestClient {
    async fn send(&self, request: ProbeRequest) -> Result<ProbeResponse, String> {
        let url = reqwest::Url::parse(&request.url).map_err(|_| "probe_url_invalid".to_string())?;
        let host = url
            .host_str()
            .ok_or_else(|| "probe_url_invalid".to_string())?
            .to_string();
        let port = url.port_or_known_default().unwrap_or(443);
        let started = std::time::Instant::now();
        let address =
            net::resolve_pinned(&host, port, request.allow_private, request.timeout).await?;
        let remaining = request.timeout.saturating_sub(started.elapsed());
        if remaining.is_zero() {
            return Err("probe_timeout".to_string());
        }
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .resolve(&host, address)
            .timeout(remaining)
            .build()
            .map_err(|_| "probe_client_failed".to_string())?;
        let mut builder = client.request(
            reqwest::Method::from_bytes(request.method.as_bytes())
                .map_err(|_| "probe_method_invalid".to_string())?,
            url,
        );
        builder = builder.timeout(remaining);
        for (key, value) in &request.headers {
            builder = builder.header(key, value);
        }
        if !request.body.is_empty() {
            builder = builder.body(request.body);
        }
        let response = builder.send().await.map_err(|error| network_code(&error))?;
        let status = response.status().as_u16();
        let mut headers = HashMap::new();
        for name in [
            "location",
            "etag",
            "retry-after",
            "x-ratelimit-reset",
            "x-ratelimit-remaining",
            "cf-mitigated",
        ] {
            if let Some(value) = response
                .headers()
                .get(name)
                .and_then(|value| value.to_str().ok())
            {
                headers.insert(name.to_string(), value.to_string());
            }
        }
        let encoded = response
            .headers()
            .get(reqwest::header::CONTENT_ENCODING)
            .is_some();
        if !encoded
            && response
                .content_length()
                .is_some_and(|len| len > request.max_bytes as u64)
        {
            return Ok(ProbeResponse {
                status,
                headers,
                body: Vec::new(),
                too_large: true,
            });
        }
        let mut body = Vec::new();
        let mut stream = response.bytes_stream();
        while let Some(chunk) = futures_util::StreamExt::next(&mut stream).await {
            let chunk = chunk.map_err(|_| "probe_failed".to_string())?;
            if body.len().saturating_add(chunk.len()) > request.max_bytes {
                return Ok(ProbeResponse {
                    status,
                    headers,
                    body: Vec::new(),
                    too_large: true,
                });
            }
            body.extend_from_slice(&chunk);
        }
        Ok(ProbeResponse {
            status,
            headers,
            body,
            too_large: false,
        })
    }

    async fn connect(&self, request: ConnectRequest) -> Result<(), String> {
        let (address, remaining) = pinned(&request).await?;
        match tokio::time::timeout(remaining, tokio::net::TcpStream::connect(address)).await {
            Ok(Ok(_)) => Ok(()),
            Ok(Err(_)) => Err("probe_connect_failed".to_string()),
            Err(_) => Err("probe_timeout".to_string()),
        }
    }

    async fn certificate_expiry(&self, request: ConnectRequest) -> Result<i64, String> {
        let (address, remaining) = pinned(&request).await?;
        tls::certificate_not_after(&request.host, address, tls::public_roots(), remaining).await
    }

    async fn primal_cache(
        &self,
        url: &str,
        note_id: &str,
        timeout: Duration,
    ) -> Result<(), String> {
        crate::primal::NativePrimal
            .converse(url, note_id, timeout)
            .await
    }

    async fn relay_subscribe(
        &self,
        url: &str,
        timeout: Duration,
        allow_private: bool,
    ) -> Result<RelaySubscription, String> {
        let timeout_ms = i64::try_from(timeout.as_millis()).unwrap_or(i64::MAX);
        crate::relay::read_relay_subscription(url, allow_private, timeout_ms).await
    }

    async fn relay_publish(
        &self,
        url: &str,
        event_json: &str,
        signer: &str,
        timeout: Duration,
        allow_private: bool,
    ) -> Result<RelayPublication, String> {
        let timeout_ms = i64::try_from(timeout.as_millis()).unwrap_or(i64::MAX);
        crate::relay::publish_and_fetch(url, event_json, signer, allow_private, timeout_ms).await
    }

    async fn electrum_server_version(
        &self,
        host: &str,
        port: u16,
        tls: bool,
        timeout: Duration,
        allow_private: bool,
    ) -> Result<String, String> {
        let request = ConnectRequest {
            host: host.to_string(),
            port,
            timeout,
            allow_private,
        };
        let (address, remaining) = pinned(&request).await?;
        electrum_exchange(host, address, tls, remaining).await
    }
}

/// The only Electrum request this process sends. It asks for the server
/// version and does not broadcast a transaction.
const ELECTRUM_SERVER_VERSION: &[u8] =
    b"{\"id\":1,\"jsonrpc\":\"2.0\",\"method\":\"server.version\",\"params\":[\"nostr-watchdog\",\"1.4\"]}\n";

async fn electrum_exchange(
    host: &str,
    address: SocketAddr,
    tls: bool,
    timeout: Duration,
) -> Result<String, String> {
    let exchange = async {
        if tls {
            let name =
                ServerName::try_from(host.to_string()).map_err(|_| "probe_tls_name_invalid")?;
            let config = ClientConfig::builder_with_provider(Arc::new(
                rustls::crypto::aws_lc_rs::default_provider(),
            ))
            .with_safe_default_protocol_versions()
            .map_err(|_| "probe_tls_failed")?
            .with_root_certificates(tls::public_roots())
            .with_no_client_auth();
            let stream = TcpStream::connect(address)
                .await
                .map_err(|_| "probe_connect_failed".to_string())?;
            let mut stream = TlsConnector::from(Arc::new(config))
                .connect(name, stream)
                .await
                .map_err(|_| "probe_tls_failed".to_string())?;
            write_version_and_read(&mut stream).await
        } else {
            let mut stream = TcpStream::connect(address)
                .await
                .map_err(|_| "probe_connect_failed".to_string())?;
            write_version_and_read(&mut stream).await
        }
    };
    tokio::time::timeout(timeout, exchange)
        .await
        .map_err(|_| "probe_timeout".to_string())?
}

async fn write_version_and_read<S>(stream: &mut S) -> Result<String, String>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    stream
        .write_all(ELECTRUM_SERVER_VERSION)
        .await
        .map_err(|_| "probe_failed".to_string())?;
    stream
        .flush()
        .await
        .map_err(|_| "probe_failed".to_string())?;
    let mut buf = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        if buf.len() >= 4_096 {
            return Err("probe_failed".to_string());
        }
        let read = stream
            .read(&mut byte)
            .await
            .map_err(|_| "probe_failed".to_string())?;
        if read == 0 {
            break;
        }
        buf.push(byte[0]);
        if byte[0] == b'\n' {
            break;
        }
    }
    if buf.is_empty() {
        return Err("probe_failed".to_string());
    }
    String::from_utf8(buf).map_err(|_| "probe_failed".to_string())
}

pub fn network_code(error: &reqwest::Error) -> String {
    if error.is_timeout() {
        "probe_timeout".to_string()
    } else if error.is_connect() {
        "probe_connect_failed".to_string()
    } else {
        "probe_failed".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn electrum_sends_only_server_version() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut line = String::new();
            let mut byte = [0u8; 1];
            loop {
                let read = socket.read(&mut byte).await.unwrap();
                if read == 0 {
                    break;
                }
                line.push(byte[0] as char);
                if byte[0] == b'\n' {
                    break;
                }
            }
            assert!(line.contains("\"method\":\"server.version\""));
            assert!(!line.contains("broadcast"));
            assert!(!line.contains("blockchain.transaction"));
            socket
                .write_all(
                    br#"{"jsonrpc":"2.0","result":["ElectrumX 1.16.0","1.4"],"id":1}
"#,
                )
                .await
                .unwrap();
        });
        let line = electrum_exchange(
            "127.0.0.1",
            SocketAddr::from(([127, 0, 0, 1], port)),
            false,
            Duration::from_secs(2),
        )
        .await
        .unwrap();
        let judged = watchdog_core::chain::judge_electrum(&line);
        assert_eq!(judged.status, watchdog_core::MonitorStatus::Healthy);
        server.await.unwrap();
    }
}
