use std::collections::{BTreeMap, HashMap};
use std::net::{Ipv4Addr, Ipv6Addr};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use antigravity_core::crypto::{to_pretty_sorted_json, write_atomic};
use antigravity_core::paths::DataPaths;
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Mutex;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use url::{Host, Url};

use crate::error::{ServiceError, ServiceResult};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpstreamProxyTarget {
    /// `"http"` | `"https"` | `"socks5"` | `"socks5h"`
    pub scheme: String,
    pub host: String,
    pub port: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password: Option<String>,
}

impl UpstreamProxyTarget {
    pub fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        let url = Url::parse(trimmed).ok()?;
        let scheme = url.scheme().to_ascii_lowercase();
        if !matches!(scheme.as_str(), "http" | "https" | "socks5" | "socks5h") {
            return None;
        }

        let host = match url.host()? {
            Host::Domain(d) => d.to_string(),
            Host::Ipv4(ip) => ip.to_string(),
            Host::Ipv6(ip) => ip.to_string(),
        };
        if host.is_empty() {
            return None;
        }

        // `url::Url::port()` returns `None` when the port equals the scheme's default (e.g. `:80` for http).
        // Preserve Swift `URL.port` semantics: require an explicit port in `1..=65535`.
        let port = match url.port() {
            Some(0) => return None,
            Some(p) => p,
            None => extract_explicit_port(trimmed)?,
        };
        if port == 0 {
            return None;
        }

        let raw_user = url.username();
        let user = if raw_user.is_empty() {
            None
        } else {
            Some(percent_decode(raw_user))
        };
        let pass = url.password().map(percent_decode);

        if pass.as_deref().is_some_and(|p| !p.is_empty())
            && user.as_deref().unwrap_or("").is_empty()
        {
            // Invariant: password requires username
            return None;
        }

        Some(Self {
            scheme,
            host,
            port,
            username: user,
            password: pass,
        })
    }
}

/// Extract an explicitly written `:port` from the authority segment of a URI string.
pub(crate) fn extract_explicit_port(raw: &str) -> Option<u16> {
    let (_, after_scheme) = raw.split_once("://")?;
    let authority_end = after_scheme
        .find(['/', '?', '#'])
        .unwrap_or(after_scheme.len());
    let authority = &after_scheme[..authority_end];
    let host_port = match authority.rsplit_once('@') {
        Some((_, hp)) => hp,
        None => authority,
    };
    let port_str = if let Some(rest) = host_port.strip_prefix('[') {
        let (_, after_bracket) = rest.split_once(']')?;
        after_bracket.strip_prefix(':')?
    } else {
        let (_, p) = host_port.rsplit_once(':')?;
        p
    };
    if port_str.is_empty() {
        return None;
    }
    let port: u16 = port_str.parse().ok()?;
    (port > 0).then_some(port)
}

pub(crate) fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PortRegistry {
    #[serde(default = "default_registry_version")]
    version: i32,
    #[serde(default)]
    ports: BTreeMap<String, u16>,
}

fn default_registry_version() -> i32 {
    1
}

impl Default for PortRegistry {
    fn default() -> Self {
        Self {
            version: 1,
            ports: BTreeMap::new(),
        }
    }
}

struct ListenerHandle {
    port: u16,
    cancel: CancellationToken,
    task: Option<JoinHandle<()>>,
}

impl Drop for ListenerHandle {
    fn drop(&mut self) {
        self.cancel.cancel();
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}

struct RouterState {
    registry: PortRegistry,
    listeners: HashMap<String, ListenerHandle>,
}

struct RouterInner {
    paths: DataPaths,
    state: Mutex<RouterState>,
    upstream_by_runtime: Arc<RwLock<HashMap<String, UpstreamProxyTarget>>>,
}

/// Deterministic loopback dual-protocol router (SOCKS5 `0x05` + HTTP CONNECT / plain HTTP on a
/// single `127.0.0.1:<port>`) terminating upstream HTTP Basic / SOCKS5 authentication so local
/// clients never see proxy passwords.
#[derive(Clone)]
pub struct LoopbackProxyRouter {
    inner: Arc<RouterInner>,
}

impl std::fmt::Debug for LoopbackProxyRouter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LoopbackProxyRouter")
            .field("root_dir", &self.inner.paths.root_dir)
            .finish()
    }
}

impl LoopbackProxyRouter {
    pub const PORT_RANGE_START: u16 = 40000;
    pub const PORT_RANGE_SIZE: u16 = 20000;
    pub const UPSTREAM_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
    pub const RELAY_IDLE_TIMEOUT: Duration = Duration::from_secs(60);

    pub fn new(paths: DataPaths) -> Self {
        let registry = std::fs::read(paths.proxy_ports_file())
            .ok()
            .and_then(|bytes| serde_json::from_slice::<PortRegistry>(&bytes).ok())
            .unwrap_or_default();

        Self {
            inner: Arc::new(RouterInner {
                paths,
                state: Mutex::new(RouterState {
                    registry,
                    listeners: HashMap::new(),
                }),
                upstream_by_runtime: Arc::new(RwLock::new(HashMap::new())),
            }),
        }
    }

    pub fn runtime_id(account_id: &str) -> String {
        format!("__antigravity_proxy__:{account_id}")
    }

    pub fn deterministic_base_port(runtime_id: &str) -> u16 {
        let digest = Sha256::digest(runtime_id.as_bytes());
        let val = ((digest[0] as u16) << 8) | (digest[1] as u16);
        Self::PORT_RANGE_START + (val % Self::PORT_RANGE_SIZE)
    }

    pub async fn ensure_listener(
        &self,
        runtime_id: &str,
        upstream: UpstreamProxyTarget,
    ) -> ServiceResult<u16> {
        {
            let mut map = self
                .inner
                .upstream_by_runtime
                .write()
                .unwrap_or_else(|e| e.into_inner());
            map.insert(runtime_id.to_string(), upstream);
        }

        let mut state = self.inner.state.lock().await;
        if let Some(existing) = state.listeners.get(runtime_id) {
            return Ok(existing.port);
        }

        let preferred = state
            .registry
            .ports
            .get(runtime_id)
            .copied()
            .unwrap_or_else(|| Self::deterministic_base_port(runtime_id));

        let (listener, bound_port) = Self::bind_loopback_port(preferred, runtime_id).await?;
        state
            .registry
            .ports
            .insert(runtime_id.to_string(), bound_port);
        self.persist_registry(&state.registry);

        let cancel = CancellationToken::new();
        let loop_cancel = cancel.clone();
        let upstreams = Arc::clone(&self.inner.upstream_by_runtime);
        let rt_id = runtime_id.to_string();

        let task = tokio::spawn(async move {
            Self::accept_loop(listener, loop_cancel, upstreams, rt_id).await;
        });

        state.listeners.insert(
            runtime_id.to_string(),
            ListenerHandle {
                port: bound_port,
                cancel,
                task: Some(task),
            },
        );
        Ok(bound_port)
    }

    pub async fn stop_listener(&self, runtime_id: &str) {
        let handle = {
            let mut state = self.inner.state.lock().await;
            state.listeners.remove(runtime_id)
        };
        {
            let mut map = self
                .inner
                .upstream_by_runtime
                .write()
                .unwrap_or_else(|e| e.into_inner());
            map.remove(runtime_id);
        }
        if let Some(handle) = handle {
            Self::shutdown_handle(handle).await;
        }
    }

    pub async fn stop_all(&self) {
        let handles: Vec<ListenerHandle> = {
            let mut state = self.inner.state.lock().await;
            state.listeners.drain().map(|(_, h)| h).collect()
        };
        {
            let mut map = self
                .inner
                .upstream_by_runtime
                .write()
                .unwrap_or_else(|e| e.into_inner());
            map.clear();
        }
        for handle in handles {
            Self::shutdown_handle(handle).await;
        }
    }

    pub async fn active_port(&self, runtime_id: &str) -> Option<u16> {
        let state = self.inner.state.lock().await;
        state.listeners.get(runtime_id).map(|h| h.port)
    }

    async fn shutdown_handle(mut handle: ListenerHandle) {
        handle.cancel.cancel();
        if let Some(task) = handle.task.take() {
            let _ = task.await;
        }
    }

    async fn bind_loopback_port(start: u16, runtime_id: &str) -> ServiceResult<(TcpListener, u16)> {
        let mut candidates = Vec::with_capacity(64 + 128 + 1);
        let range_end = Self::PORT_RANGE_START + Self::PORT_RANGE_SIZE;
        let base_port = if start >= Self::PORT_RANGE_START && start < range_end {
            start
        } else {
            if start > 0 {
                candidates.push(start);
            }
            Self::deterministic_base_port(runtime_id)
        };

        let base_offset = (base_port - Self::PORT_RANGE_START) as usize;
        let range_size = Self::PORT_RANGE_SIZE as usize;

        // 64 sequential probes
        for offset in 0..64 {
            let p = Self::PORT_RANGE_START + ((base_offset + offset) % range_size) as u16;
            candidates.push(p);
        }
        // 128 stride-997 probes
        for step in 1..=128 {
            let p = Self::PORT_RANGE_START + ((base_offset + step * 997) % range_size) as u16;
            candidates.push(p);
        }

        for port in candidates {
            if let Ok(listener) = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).await {
                let actual = listener.local_addr().map(|a| a.port()).unwrap_or(port);
                return Ok((listener, actual));
            }
        }

        // Ephemeral fallback (`0`)
        if let Ok(listener) = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await {
            if let Ok(addr) = listener.local_addr() {
                return Ok((listener, addr.port()));
            }
        }

        Err(ServiceError::Message(
            "无法分配本地环回代理端口".to_string(),
        ))
    }

    fn persist_registry(&self, registry: &PortRegistry) {
        if let Ok(data) = to_pretty_sorted_json(registry) {
            let _ = write_atomic(&data, &self.inner.paths.proxy_ports_file(), 0o600, false);
        }
    }

    async fn accept_loop(
        listener: TcpListener,
        cancel: CancellationToken,
        upstreams: Arc<RwLock<HashMap<String, UpstreamProxyTarget>>>,
        runtime_id: String,
    ) {
        loop {
            let accepted = tokio::select! {
                _ = cancel.cancelled() => break,
                res = listener.accept() => res,
            };

            let (stream, _) = match accepted {
                Ok(pair) => pair,
                Err(_) => break,
            };

            let upstream = {
                let guard = upstreams.read().unwrap_or_else(|e| e.into_inner());
                guard.get(&runtime_id).cloned()
            };

            let Some(upstream) = upstream else {
                continue;
            };

            tokio::spawn(async move {
                Self::handle_connection(stream, upstream).await;
            });
        }
    }

    // MARK: - Single-Port Dual Protocol Handler (SOCKS5 0x05 vs HTTP CONNECT / Plain HTTP)

    async fn handle_connection(client: TcpStream, upstream: UpstreamProxyTarget) {
        let mut first_byte = [0u8; 1];
        let peeked =
            tokio::time::timeout(Self::UPSTREAM_CONNECT_TIMEOUT, client.peek(&mut first_byte))
                .await;
        match peeked {
            Ok(Ok(1)) => {}
            _ => return,
        }

        if first_byte[0] == 0x05 {
            Self::handle_socks5_client(client, upstream).await;
        } else if first_byte[0].is_ascii_alphabetic() {
            Self::handle_http_client(client, upstream).await;
        }
    }

    async fn handle_socks5_client(mut client: TcpStream, upstream: UpstreamProxyTarget) {
        // Read local greeting: VER, NMETHODS, METHODS...
        let mut head = [0u8; 2];
        if tokio::time::timeout(Self::UPSTREAM_CONNECT_TIMEOUT, client.read_exact(&mut head))
            .await
            .is_err()
            || head[0] != 0x05
        {
            return;
        }
        let n_methods = head[1] as usize;
        let mut methods = vec![0u8; n_methods];
        if tokio::time::timeout(
            Self::UPSTREAM_CONNECT_TIMEOUT,
            client.read_exact(&mut methods),
        )
        .await
        .is_err()
        {
            return;
        }

        // Reply NO AUTH REQUIRED (0x05 0x00)
        if client.write_all(&[0x05, 0x00]).await.is_err() {
            return;
        }

        // Read CONNECT request: VER CMD RSV ATYP ...
        let mut req_head = [0u8; 4];
        if tokio::time::timeout(
            Self::UPSTREAM_CONNECT_TIMEOUT,
            client.read_exact(&mut req_head),
        )
        .await
        .is_err()
        {
            return;
        }
        if req_head[0] != 0x05 || req_head[1] != 0x01 {
            let _ = client
                .write_all(&[0x05, 0x07, 0x00, 0x01, 0, 0, 0, 0, 0, 0])
                .await;
            return;
        }

        let target_host = match req_head[3] {
            0x01 => {
                // IPv4
                let mut ip = [0u8; 4];
                if client.read_exact(&mut ip).await.is_err() {
                    return;
                }
                Ipv4Addr::from(ip).to_string()
            }
            0x03 => {
                // Domain
                let mut len_b = [0u8; 1];
                if client.read_exact(&mut len_b).await.is_err() {
                    return;
                }
                let mut dom = vec![0u8; len_b[0] as usize];
                if client.read_exact(&mut dom).await.is_err() {
                    return;
                }
                String::from_utf8_lossy(&dom).into_owned()
            }
            0x04 => {
                // IPv6
                let mut ip6 = [0u8; 16];
                if client.read_exact(&mut ip6).await.is_err() {
                    return;
                }
                Ipv6Addr::from(ip6).to_string()
            }
            _ => return,
        };

        let mut port_bytes = [0u8; 2];
        if client.read_exact(&mut port_bytes).await.is_err() {
            return;
        }
        let target_port = u16::from_be_bytes(port_bytes);

        let Some(up_stream) =
            Self::connect_to_target_via_upstream(&target_host, target_port, &upstream).await
        else {
            let _ = client
                .write_all(&[0x05, 0x05, 0x00, 0x01, 0, 0, 0, 0, 0, 0])
                .await;
            return;
        };

        if client
            .write_all(&[0x05, 0x00, 0x00, 0x01, 0, 0, 0, 0, 0, 0])
            .await
            .is_err()
        {
            return;
        }

        Self::relay_bidirectional(client, up_stream).await;
    }

    async fn handle_http_client(client: TcpStream, upstream: UpstreamProxyTarget) {
        let mut reader = BufReader::new(client);
        let Some(header_data) = Self::read_http_headers(&mut reader, 16 * 1024).await else {
            return;
        };
        let buffered_tail = reader.buffer().to_vec();
        let mut client = reader.into_inner();

        let Ok(header_text) = std::str::from_utf8(&header_data) else {
            return;
        };
        let Some(request_line) = header_text.split("\r\n").next() else {
            return;
        };
        let mut parts = request_line.split_whitespace();
        let (Some(method_raw), Some(target)) = (parts.next(), parts.next()) else {
            return;
        };
        let method = method_raw.to_ascii_uppercase();

        if method == "CONNECT" {
            let (host, port) = parse_connect_host_port(target);
            if host.is_empty() {
                let _ = client
                    .write_all(b"HTTP/1.1 400 Bad Request\r\n\r\n")
                    .await;
                return;
            }
            let Some(mut up_stream) =
                Self::connect_to_target_via_upstream(&host, port, &upstream).await
            else {
                let _ = client
                    .write_all(b"HTTP/1.1 502 Bad Gateway\r\n\r\n")
                    .await;
                return;
            };
            if client
                .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
                .await
                .is_err()
            {
                return;
            }
            if !buffered_tail.is_empty() && up_stream.write_all(&buffered_tail).await.is_err() {
                return;
            }
            Self::relay_bidirectional(client, up_stream).await;
        } else {
            // Plain HTTP proxy request
            let Ok(url) = Url::parse(target) else {
                return;
            };
            let host = match url.host() {
                Some(Host::Domain(d)) => d.to_string(),
                Some(Host::Ipv4(ip)) => ip.to_string(),
                Some(Host::Ipv6(ip)) => ip.to_string(),
                None => return,
            };
            let port = url.port_or_known_default().unwrap_or(80);

            if upstream.scheme == "http" || upstream.scheme == "https" {
                let Some(mut up_stream) = Self::tcp_connect(&upstream.host, upstream.port).await
                else {
                    return;
                };
                let mut injected = header_text.to_string();
                if let Some(ref user) = upstream.username {
                    let cred = BASE64.encode(format!(
                        "{}:{}",
                        user,
                        upstream.password.as_deref().unwrap_or("")
                    ));
                    if let Some(idx) = injected.find("\r\n\r\n") {
                        injected.insert_str(idx, &format!("\r\nProxy-Authorization: Basic {cred}"));
                    }
                }
                if up_stream.write_all(injected.as_bytes()).await.is_err() {
                    return;
                }
                if !buffered_tail.is_empty() && up_stream.write_all(&buffered_tail).await.is_err() {
                    return;
                }
                Self::relay_bidirectional(client, up_stream).await;
            } else {
                let Some(mut up_stream) =
                    Self::connect_to_target_via_upstream(&host, port, &upstream).await
                else {
                    return;
                };
                if up_stream.write_all(&header_data).await.is_err() {
                    return;
                }
                if !buffered_tail.is_empty() && up_stream.write_all(&buffered_tail).await.is_err() {
                    return;
                }
                Self::relay_bidirectional(client, up_stream).await;
            }
        }
    }

    async fn connect_to_target_via_upstream(
        target_host: &str,
        target_port: u16,
        upstream: &UpstreamProxyTarget,
    ) -> Option<TcpStream> {
        let mut stream = Self::tcp_connect(&upstream.host, upstream.port).await?;

        let handshake = async {
            if upstream.scheme == "http" || upstream.scheme == "https" {
                let authority = format_host_port(target_host, target_port);
                let mut req = format!(
                    "CONNECT {authority} HTTP/1.1\r\nHost: {authority}\r\n"
                );
                if let Some(ref user) = upstream.username {
                    let cred = BASE64.encode(format!(
                        "{}:{}",
                        user,
                        upstream.password.as_deref().unwrap_or("")
                    ));
                    req.push_str(&format!("Proxy-Authorization: Basic {cred}\r\n"));
                }
                req.push_str("\r\n");

                stream.write_all(req.as_bytes()).await.ok()?;
                let resp = Self::read_until_header_end_unbuffered(&mut stream, 8192).await?;
                let resp_str = std::str::from_utf8(&resp).ok()?;
                if !resp_str.contains(" 200 ") {
                    return None;
                }
                Some(stream)
            } else {
                // Upstream SOCKS5 handshake (with optional RFC 1929 username/password auth)
                let has_auth = !upstream.username.as_deref().unwrap_or("").is_empty();
                let methods: &[u8] = if has_auth {
                    &[0x05, 0x02, 0x00, 0x02]
                } else {
                    &[0x05, 0x01, 0x00]
                };
                stream.write_all(methods).await.ok()?;

                let mut choice = [0u8; 2];
                stream.read_exact(&mut choice).await.ok()?;
                if choice[0] != 0x05 {
                    return None;
                }

                if choice[1] == 0x02 {
                    let u_bytes = upstream.username.as_deref().unwrap_or("").as_bytes();
                    let p_bytes = upstream.password.as_deref().unwrap_or("").as_bytes();
                    if u_bytes.len() > 255 || p_bytes.len() > 255 {
                        return None;
                    }
                    let mut auth = Vec::with_capacity(3 + u_bytes.len() + p_bytes.len());
                    auth.push(0x01);
                    auth.push(u_bytes.len() as u8);
                    auth.extend_from_slice(u_bytes);
                    auth.push(p_bytes.len() as u8);
                    auth.extend_from_slice(p_bytes);
                    stream.write_all(&auth).await.ok()?;

                    let mut auth_resp = [0u8; 2];
                    stream.read_exact(&mut auth_resp).await.ok()?;
                    if auth_resp[1] != 0x00 {
                        return None;
                    }
                } else if choice[1] != 0x00 {
                    return None;
                }

                let host_bytes = target_host.as_bytes();
                if host_bytes.len() > 255 {
                    return None;
                }
                let mut req = Vec::with_capacity(7 + host_bytes.len());
                req.extend_from_slice(&[0x05, 0x01, 0x00, 0x03, host_bytes.len() as u8]);
                req.extend_from_slice(host_bytes);
                req.extend_from_slice(&target_port.to_be_bytes());
                stream.write_all(&req).await.ok()?;

                let mut rep_head = [0u8; 4];
                stream.read_exact(&mut rep_head).await.ok()?;
                if rep_head[1] != 0x00 {
                    return None;
                }
                let skip_len = match rep_head[3] {
                    0x01 => 6usize,
                    0x04 => 18usize,
                    0x03 => {
                        let mut l = [0u8; 1];
                        stream.read_exact(&mut l).await.ok()?;
                        l[0] as usize + 2
                    }
                    _ => return None,
                };
                let mut discard = vec![0u8; skip_len];
                stream.read_exact(&mut discard).await.ok()?;
                Some(stream)
            }
        };

        tokio::time::timeout(Self::UPSTREAM_CONNECT_TIMEOUT, handshake)
            .await
            .ok()
            .flatten()
    }

    async fn tcp_connect(host: &str, port: u16) -> Option<TcpStream> {
        tokio::time::timeout(
            Self::UPSTREAM_CONNECT_TIMEOUT,
            TcpStream::connect((host, port)),
        )
        .await
        .ok()
        .and_then(Result::ok)
    }

    async fn relay_bidirectional(mut a: TcpStream, mut b: TcpStream) {
        let (mut ar, mut aw) = a.split();
        let (mut br, mut bw) = b.split();

        let mut buf_a = vec![0u8; 16 * 1024];
        let mut buf_b = vec![0u8; 16 * 1024];
        let mut a_eof = false;
        let mut b_eof = false;

        while !(a_eof && b_eof) {
            let step = tokio::time::timeout(Self::RELAY_IDLE_TIMEOUT, async {
                tokio::select! {
                    res = ar.read(&mut buf_a), if !a_eof => {
                        match res {
                            Ok(0) => {
                                a_eof = true;
                                let _ = bw.shutdown().await;
                                true
                            }
                            Ok(n) => bw.write_all(&buf_a[..n]).await.is_ok(),
                            Err(_) => false,
                        }
                    }
                    res = br.read(&mut buf_b), if !b_eof => {
                        match res {
                            Ok(0) => {
                                b_eof = true;
                                let _ = aw.shutdown().await;
                                true
                            }
                            Ok(n) => aw.write_all(&buf_b[..n]).await.is_ok(),
                            Err(_) => false,
                        }
                    }
                }
            })
            .await;

            match step {
                Ok(true) => {}
                _ => break,
            }
        }
    }

    async fn read_http_headers(
        reader: &mut BufReader<TcpStream>,
        max_bytes: usize,
    ) -> Option<Vec<u8>> {
        let fut = async {
            let mut out = Vec::with_capacity(512);
            loop {
                let mut line = Vec::new();
                let n = reader.read_until(b'\n', &mut line).await.ok()?;
                if n == 0 {
                    return None;
                }
                if out.len() + line.len() > max_bytes {
                    return None;
                }
                out.extend_from_slice(&line);
                if out.ends_with(b"\r\n\r\n") {
                    return Some(out);
                }
            }
        };
        tokio::time::timeout(Self::UPSTREAM_CONNECT_TIMEOUT, fut)
            .await
            .ok()
            .flatten()
    }

    async fn read_until_header_end_unbuffered(
        stream: &mut TcpStream,
        max_bytes: usize,
    ) -> Option<Vec<u8>> {
        let mut out = Vec::with_capacity(256);
        let mut byte = [0u8; 1];
        while out.len() < max_bytes {
            let n = stream.read(&mut byte).await.ok()?;
            if n == 0 {
                return None;
            }
            out.push(byte[0]);
            if out.ends_with(b"\r\n\r\n") {
                return Some(out);
            }
        }
        None
    }
}

fn parse_connect_host_port(target: &str) -> (String, u16) {
    if let Some(rest) = target.strip_prefix('[') {
        if let Some((host, after)) = rest.split_once(']') {
            let port = after
                .strip_prefix(':')
                .and_then(|p| p.parse::<u16>().ok())
                .unwrap_or(443);
            return (host.to_string(), port);
        }
    }
    match target.rsplit_once(':') {
        Some((host, port_str)) => (host.to_string(), port_str.parse::<u16>().unwrap_or(443)),
        None => (target.to_string(), 443),
    }
}

fn format_host_port(host: &str, port: u16) -> String {
    if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    fn temp_paths(label: &str) -> DataPaths {
        let dir = std::env::temp_dir().join(format!("agv-router-{label}-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        DataPaths::new(dir, None)
    }

    #[test]
    fn upstream_proxy_target_parse_enforces_invariants() {
        // Password without username rejected
        assert!(UpstreamProxyTarget::parse("http://:secret@1.2.3.4:8080").is_none());
        // Missing port rejected
        assert!(UpstreamProxyTarget::parse("http://1.2.3.4").is_none());
        // Zero port rejected
        assert!(UpstreamProxyTarget::parse("http://1.2.3.4:0").is_none());
        // Unsupported scheme rejected
        assert!(UpstreamProxyTarget::parse("ftp://1.2.3.4:21").is_none());

        // Explicit default port accepted
        let p80 = UpstreamProxyTarget::parse("http://1.2.3.4:80").unwrap();
        assert_eq!(p80.port, 80);

        // Full socks5h with percent-encoded creds accepted
        let s5 = UpstreamProxyTarget::parse("socks5h://user%40a:p%3Ass@1.2.3.4:1080").unwrap();
        assert_eq!(s5.scheme, "socks5h");
        assert_eq!(s5.host, "1.2.3.4");
        assert_eq!(s5.port, 1080);
        assert_eq!(s5.username.as_deref(), Some("user@a"));
        assert_eq!(s5.password.as_deref(), Some("p:ss"));
    }

    #[test]
    fn deterministic_port_in_expected_range() {
        let rt_id = LoopbackProxyRouter::runtime_id("acc-123");
        assert_eq!(rt_id, "__antigravity_proxy__:acc-123");
        let p1 = LoopbackProxyRouter::deterministic_base_port(&rt_id);
        let p2 = LoopbackProxyRouter::deterministic_base_port(&rt_id);
        assert_eq!(p1, p2);
        assert!((40000..60000).contains(&p1));
    }

    #[tokio::test]
    async fn loopback_router_socks5_and_http_connect_relay_with_upstream_auth() {
        let paths = temp_paths("dual");
        let router = LoopbackProxyRouter::new(paths.clone());

        // 1. Start a mock echo target server
        let echo_listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let echo_port = echo_listener.local_addr().unwrap().port();
        let echo_task = tokio::spawn(async move {
            loop {
                let Ok((mut s, _)) = echo_listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let mut buf = [0u8; 1024];
                    if let Ok(n) = s.read(&mut buf).await {
                        if n > 0 {
                            let _ = s.write_all(&buf[..n]).await;
                        }
                    }
                });
            }
        });

        // 2. Start a mock upstream HTTP proxy requiring Basic auth `alice:topsecret`
        let up_listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let up_port = up_listener.local_addr().unwrap().port();
        let expected_auth = format!(
            "Proxy-Authorization: Basic {}",
            BASE64.encode("alice:topsecret")
        );
        let expected_auth_clone = expected_auth.clone();
        let up_task = tokio::spawn(async move {
            loop {
                let Ok((mut s, _)) = up_listener.accept().await else {
                    break;
                };
                let auth = expected_auth_clone.clone();
                tokio::spawn(async move {
                    let mut hdr = Vec::new();
                    let mut b = [0u8; 1];
                    while !hdr.ends_with(b"\r\n\r\n") {
                        if s.read(&mut b).await.unwrap_or(0) == 0 {
                            return;
                        }
                        hdr.push(b[0]);
                    }
                    let text = String::from_utf8_lossy(&hdr);
                    if !text.contains(&auth) {
                        let _ = s
                            .write_all(b"HTTP/1.1 407 Proxy Authentication Required\r\n\r\n")
                            .await;
                        return;
                    }
                    let first_line = text.lines().next().unwrap_or("");
                    let mut parts = first_line.split_whitespace();
                    let _method = parts.next().unwrap_or("");
                    let target = parts.next().unwrap_or("");
                    let (host, port) = parse_connect_host_port(target);
                    if let Ok(mut dst) = TcpStream::connect((host.as_str(), port)).await {
                        let _ = s
                            .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
                            .await;
                        let _ = tokio::io::copy_bidirectional(&mut s, &mut dst).await;
                    }
                });
            }
        });

        // 3. Start loopback router targeting the authenticated upstream proxy
        let upstream = UpstreamProxyTarget::parse(&format!(
            "http://alice:topsecret@127.0.0.1:{up_port}"
        ))
        .unwrap();
        let rt_id = LoopbackProxyRouter::runtime_id("test-dual");
        let port = router.ensure_listener(&rt_id, upstream).await.unwrap();
        assert_eq!(router.active_port(&rt_id).await, Some(port));

        // 4. Test SOCKS5 (no local auth) -> upstream HTTP CONNECT (with auth) -> echo server
        {
            let mut c = TcpStream::connect((Ipv4Addr::LOCALHOST, port))
                .await
                .unwrap();
            c.write_all(&[0x05, 0x01, 0x00]).await.unwrap();
            let mut g_resp = [0u8; 2];
            c.read_exact(&mut g_resp).await.unwrap();
            assert_eq!(g_resp, [0x05, 0x00]);

            // CONNECT 127.0.0.1:echo_port via IPv4
            let mut req = vec![0x05, 0x01, 0x00, 0x01, 127, 0, 0, 1];
            req.extend_from_slice(&echo_port.to_be_bytes());
            c.write_all(&req).await.unwrap();
            let mut r_resp = [0u8; 10];
            c.read_exact(&mut r_resp).await.unwrap();
            assert_eq!(r_resp[1], 0x00);

            c.write_all(b"hello-socks5").await.unwrap();
            let mut echoed = [0u8; 12];
            c.read_exact(&mut echoed).await.unwrap();
            assert_eq!(&echoed, b"hello-socks5");
        }

        // 5. Test HTTP CONNECT (no local auth) -> upstream HTTP CONNECT (with auth) -> echo server
        {
            let mut c = TcpStream::connect((Ipv4Addr::LOCALHOST, port))
                .await
                .unwrap();
            let req = format!(
                "CONNECT 127.0.0.1:{echo_port} HTTP/1.1\r\nHost: 127.0.0.1:{echo_port}\r\n\r\n"
            );
            c.write_all(req.as_bytes()).await.unwrap();
            let mut resp = Vec::new();
            let mut b = [0u8; 1];
            while !resp.ends_with(b"\r\n\r\n") {
                c.read_exact(&mut b).await.unwrap();
                resp.push(b[0]);
            }
            assert!(String::from_utf8_lossy(&resp).contains("200 Connection Established"));

            c.write_all(b"hello-http").await.unwrap();
            let mut echoed = [0u8; 10];
            c.read_exact(&mut echoed).await.unwrap();
            assert_eq!(&echoed, b"hello-http");
        }

        // 6. Port persisted in codex-proxy-desktop-ports.json
        assert!(paths.proxy_ports_file().exists());

        router.stop_all().await;
        assert_eq!(router.active_port(&rt_id).await, None);
        echo_task.abort();
        up_task.abort();
        let _ = std::fs::remove_dir_all(&paths.root_dir);
    }

    #[tokio::test]
    async fn loopback_router_plain_http_auth_injection_and_upstream_socks5_rfc1929() {
        let paths = temp_paths("socks5-plain");
        let router = LoopbackProxyRouter::new(paths.clone());

        // 1. Mock upstream HTTP proxy inspecting injected Proxy-Authorization on plain HTTP GET
        let http_up_listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let http_up_port = http_up_listener.local_addr().unwrap().port();
        let expected_auth = format!("Proxy-Authorization: Basic {}", BASE64.encode("bob:pw123"));
        let expected_auth_clone = expected_auth.clone();
        let http_up_task = tokio::spawn(async move {
            if let Ok((mut s, _)) = http_up_listener.accept().await {
                let mut hdr = Vec::new();
                let mut b = [0u8; 1];
                while !hdr.ends_with(b"\r\n\r\n") {
                    if s.read(&mut b).await.unwrap_or(0) == 0 {
                        return;
                    }
                    hdr.push(b[0]);
                }
                let text = String::from_utf8_lossy(&hdr);
                if text.contains(&expected_auth_clone) {
                    let _ = s
                        .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nOK")
                        .await;
                } else {
                    let _ = s.write_all(b"HTTP/1.1 407 Denied\r\n\r\n").await;
                }
            }
        });

        let http_upstream =
            UpstreamProxyTarget::parse(&format!("http://bob:pw123@127.0.0.1:{http_up_port}"))
                .unwrap();
        let rt_http = LoopbackProxyRouter::runtime_id("plain-http");
        let local_http_port = router.ensure_listener(&rt_http, http_upstream).await.unwrap();
        {
            let mut c = TcpStream::connect((Ipv4Addr::LOCALHOST, local_http_port))
                .await
                .unwrap();
            c.write_all(b"GET http://example.com/test HTTP/1.1\r\nHost: example.com\r\n\r\n")
                .await
                .unwrap();
            let mut resp = Vec::new();
            c.read_to_end(&mut resp).await.unwrap();
            assert!(String::from_utf8_lossy(&resp).starts_with("HTTP/1.1 200 OK"));
        }

        // 2. Mock upstream SOCKS5 proxy requiring RFC 1929 username/password (`u1:p1`)
        let s5_up_listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let s5_up_port = s5_up_listener.local_addr().unwrap().port();
        let s5_up_task = tokio::spawn(async move {
            if let Ok((mut s, _)) = s5_up_listener.accept().await {
                let mut greet = [0u8; 2];
                if s.read_exact(&mut greet).await.is_err() {
                    return;
                }
                let mut methods = vec![0u8; greet[1] as usize];
                if s.read_exact(&mut methods).await.is_err() {
                    return;
                }
                // Demand RFC 1929 user/pass auth (0x02)
                let _ = s.write_all(&[0x05, 0x02]).await;
                let mut ver_ulen = [0u8; 2];
                if s.read_exact(&mut ver_ulen).await.is_err() {
                    return;
                }
                let mut u = vec![0u8; ver_ulen[1] as usize];
                let _ = s.read_exact(&mut u).await;
                let mut plen = [0u8; 1];
                let _ = s.read_exact(&mut plen).await;
                let mut p = vec![0u8; plen[0] as usize];
                let _ = s.read_exact(&mut p).await;
                if u == b"u1" && p == b"p1" {
                    let _ = s.write_all(&[0x01, 0x00]).await;
                } else {
                    let _ = s.write_all(&[0x01, 0x01]).await;
                    return;
                }
                // Read SOCKS5 domain CONNECT request
                let mut req_head = [0u8; 4];
                if s.read_exact(&mut req_head).await.is_err() {
                    return;
                }
                let mut dlen = [0u8; 1];
                let _ = s.read_exact(&mut dlen).await;
                let mut dom = vec![0u8; dlen[0] as usize];
                let _ = s.read_exact(&mut dom).await;
                let mut port_b = [0u8; 2];
                let _ = s.read_exact(&mut port_b).await;
                let _ = s
                    .write_all(&[0x05, 0x00, 0x00, 0x01, 127, 0, 0, 1, 0, 0])
                    .await;
                let _ = s.write_all(b"socks5-ok").await;
            }
        });

        let s5_upstream =
            UpstreamProxyTarget::parse(&format!("socks5h://u1:p1@127.0.0.1:{s5_up_port}")).unwrap();
        let rt_s5 = LoopbackProxyRouter::runtime_id("upstream-s5");
        let local_s5_port = router.ensure_listener(&rt_s5, s5_upstream).await.unwrap();
        {
            let mut c = TcpStream::connect((Ipv4Addr::LOCALHOST, local_s5_port))
                .await
                .unwrap();
            c.write_all(&[0x05, 0x01, 0x00]).await.unwrap();
            let mut g_resp = [0u8; 2];
            c.read_exact(&mut g_resp).await.unwrap();
            assert_eq!(g_resp, [0x05, 0x00]);

            // CONNECT using Domain ATYP=0x03
            let domain = b"example.com";
            let mut req = vec![0x05, 0x01, 0x00, 0x03, domain.len() as u8];
            req.extend_from_slice(domain);
            req.extend_from_slice(&443u16.to_be_bytes());
            c.write_all(&req).await.unwrap();

            let mut r_resp = [0u8; 10];
            c.read_exact(&mut r_resp).await.unwrap();
            assert_eq!(r_resp[1], 0x00);

            let mut msg = [0u8; 9];
            c.read_exact(&mut msg).await.unwrap();
            assert_eq!(&msg, b"socks5-ok");
        }

        router.stop_all().await;
        http_up_task.abort();
        s5_up_task.abort();
        let _ = std::fs::remove_dir_all(&paths.root_dir);
    }
}
