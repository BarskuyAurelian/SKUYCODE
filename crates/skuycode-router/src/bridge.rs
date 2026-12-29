//! A loopback HTTP proxy that forwards traffic through an upstream SOCKS5 proxy.
//!
//! The bundled engine understands `HTTP_PROXY`/`HTTPS_PROXY` (HTTP `CONNECT` and plain HTTP
//! proxy requests) but not every runtime speaks SOCKS5; this bridge listens on an ephemeral
//! `127.0.0.1` port and relays each client request over a fresh SOCKS5 connection (RFC 1928,
//! with optional RFC 1929 username/password authentication). `socks5` and `socks5h` both send
//! the hostname to the SOCKS proxy so DNS resolution happens upstream.

use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::thread;
use std::time::Duration;

const MAX_HEAD: usize = 64 * 1024;
/// Upstream TCP connect timeout for one relayed request.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(4);
/// Client read/write and upstream handshake timeout for one relayed request.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
const RELAY_IDLE_TIMEOUT: Duration = Duration::from_secs(300);

#[derive(Clone)]
struct SocksUpstream {
    host: String,
    port: u16,
    username: Option<String>,
    password: Option<String>,
}

#[derive(Clone)]
enum ProxyTarget {
    Socks(SocksUpstream),
    Http { host: String, port: u16 },
}

/// A stable loopback HTTP proxy whose upstream target can be swapped in place.
///
/// The bundled engine is given this one `http://127.0.0.1:<port>` URL and keeps it across
/// Cloudflare WARP rotations. [`set_http_upstream`](Self::set_http_upstream) moves new
/// connections to a fresh upstream generation without restarting the engine or tunnel;
/// [`clear_upstream`](Self::clear_upstream) fails new connections closed with HTTP 502 so
/// traffic never leaks direct while no healthy route exists.
pub struct FixedProxy {
    port: u16,
    local: SocketAddr,
    stop: Arc<AtomicBool>,
    target: Arc<RwLock<Option<ProxyTarget>>>,
    generation: Arc<AtomicU64>,
}

impl FixedProxy {
    /// Starts a stable loopback proxy on `127.0.0.1:port` (0 picks an ephemeral port). It starts
    /// with no upstream target, so new requests fail closed until an upstream is set.
    pub fn start(port: u16) -> Result<Self, String> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))
            .map_err(|err| format!("could not bind the local router proxy on 127.0.0.1:{port}: {err}"))?;
        let local = listener
            .local_addr()
            .map_err(|err| format!("could not read the local router proxy address: {err}"))?;
        let stop = Arc::new(AtomicBool::new(false));
        let stop_thread = Arc::clone(&stop);
        let target: Arc<RwLock<Option<ProxyTarget>>> = Arc::new(RwLock::new(None));
        let target_thread = Arc::clone(&target);
        let generation = Arc::new(AtomicU64::new(0));
        thread::Builder::new()
            .name("skuycode-router-fixed".into())
            .spawn(move || {
                while !stop_thread.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            if stop_thread.load(Ordering::Relaxed) {
                                break;
                            }
                            let _ = stream.set_nonblocking(false);
                            let current = target_thread
                                .read()
                                .unwrap_or_else(std::sync::PoisonError::into_inner)
                                .clone();
                            let _ = thread::Builder::new()
                                .name("skuycode-router-fixed-conn".into())
                                .spawn(move || match current {
                                    Some(current) => {
                                        let _ = handle_client(stream, current);
                                    }
                                    None => {
                                        let mut stream = stream;
                                        let _ = write_error(
                                            &mut stream,
                                            502,
                                            "Bad Gateway",
                                            "SkuyRouter has no healthy upstream route",
                                        );
                                    }
                                });
                        }
                        Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
                        Err(_) => thread::sleep(Duration::from_millis(10)),
                    }
                }
            })
            .map_err(|err| format!("could not start the local router proxy thread: {err}"))?;
        Ok(Self { port: local.port(), local, stop, target, generation })
    }

    /// Points new connections at a loopback HTTP upstream proxy (Cloudflare WARP local proxy).
    /// Returns the new upstream generation counter.
    pub fn set_http_upstream(&self, host: &str, port: u16) -> u64 {
        let host = host.trim();
        let host = if host.is_empty() { "127.0.0.1" } else { host };
        *self.target.write().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(ProxyTarget::Http {
            host: host.to_owned(),
            port,
        });
        self.generation.fetch_add(1, Ordering::Release) + 1
    }

    /// Points new connections at an upstream SOCKS5 proxy. Returns the generation counter.
    pub fn set_socks_upstream(
        &self,
        host: &str,
        port: u16,
        username: Option<&str>,
        password: Option<&str>,
    ) -> u64 {
        *self.target.write().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(ProxyTarget::Socks(
            SocksUpstream {
                host: host.trim().to_owned(),
                port,
                username: username.filter(|u| !u.is_empty()).map(str::to_owned),
                password: password.map(str::to_owned),
            },
        ));
        self.generation.fetch_add(1, Ordering::Release) + 1
    }

    /// Removes the upstream target so new connections fail closed with HTTP 502.
    pub fn clear_upstream(&self) -> u64 {
        *self.target.write().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
        self.generation.fetch_add(1, Ordering::Release) + 1
    }

    /// Whether an upstream target is currently installed.
    pub fn has_upstream(&self) -> bool {
        self.target
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_some()
    }

    /// Monotonic generation counter; bumps on every upstream swap or clear.
    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    /// The loopback port the proxy listens on.
    pub fn port(&self) -> u16 {
        self.port
    }

    /// The loopback address the proxy listens on.
    pub fn local_addr(&self) -> SocketAddr {
        self.local
    }

    /// Whether the accept loop is still running.
    pub fn is_running(&self) -> bool {
        !self.stop.load(Ordering::Relaxed)
    }
}

impl Drop for FixedProxy {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = TcpStream::connect_timeout(&self.local, Duration::from_millis(200));
    }
}

/// A running loopback HTTP-to-SOCKS5 bridge. Dropping it stops its accept loop.
pub struct SocksBridge {
    port: u16,
    local: SocketAddr,
    stop: Arc<AtomicBool>,
}

impl SocksBridge {
    /// Starts a bridge on `127.0.0.1:0`. `host`/`port` address the upstream SOCKS5 proxy;
    /// `username`/`password` are offered with RFC 1929 when present.
    pub fn start(
        host: &str,
        port: u16,
        username: Option<&str>,
        password: Option<&str>,
    ) -> Result<Self, String> {
        let host = host.trim();
        if host.is_empty() {
            return Err("The SOCKS5 proxy host is empty.".into());
        }
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .map_err(|err| format!("could not open a local bridge port: {err}"))?;
        let local = listener
            .local_addr()
            .map_err(|err| format!("could not read the local bridge address: {err}"))?;
        let stop = Arc::new(AtomicBool::new(false));
        let stop_thread = Arc::clone(&stop);
        let upstream = Arc::new(ProxyTarget::Socks(SocksUpstream {
            host: host.to_owned(),
            port,
            username: username.filter(|u| !u.is_empty()).map(str::to_owned),
            password: password.map(str::to_owned),
        }));
        // Blocking accept so an idle bridge wakes no thread. Dropping the bridge sets `stop` and
        // connects to the loopback port once to wake the accept loop so it exits promptly.
        thread::Builder::new()
            .name("skuycode-router-bridge".into())
            .spawn(move || {
                while !stop_thread.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            if stop_thread.load(Ordering::Relaxed) {
                                break;
                            }
                            // On Windows an accepted socket can inherit the listener's non-blocking
                            // mode; switch the connection back to blocking I/O.
                            let _ = stream.set_nonblocking(false);
                            let upstream = Arc::clone(&upstream);
                            let _ = thread::Builder::new()
                                .name("skuycode-router-bridge-conn".into())
                                .spawn(move || {
                                    let _ = handle_client(stream, (*upstream).clone());
                                });
                        }
                        Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
                        Err(_) => thread::sleep(Duration::from_millis(10)),
                    }
                }
            })
            .map_err(|err| format!("could not start the local bridge thread: {err}"))?;
        Ok(Self { port: local.port(), local, stop })
    }

    /// The loopback port the bridge listens on.
    pub fn port(&self) -> u16 {
        self.port
    }

    /// The loopback address the bridge listens on.
    pub fn local_addr(&self) -> SocketAddr {
        self.local
    }

    /// Whether the accept loop is still running.
    pub fn is_running(&self) -> bool {
        !self.stop.load(Ordering::Relaxed)
    }
}

impl Drop for SocksBridge {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // Wake the blocking accept loop; it sees `stop` and exits without serving the connection.
        let _ = TcpStream::connect_timeout(&self.local, Duration::from_millis(200));
    }
}

fn handle_client(mut client: TcpStream, upstream: ProxyTarget) -> io::Result<()> {
    let _ = client.set_read_timeout(Some(HANDSHAKE_TIMEOUT));
    let _ = client.set_write_timeout(Some(HANDSHAKE_TIMEOUT));
    let Some((head, rest)) = read_head(&mut client)? else {
        return Ok(());
    };
    let head_text = String::from_utf8_lossy(&head);
    let mut lines = head_text.split("\r\n");
    let request_line = lines.next().unwrap_or("");
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("");
    let version = parts.next().unwrap_or("HTTP/1.1");
    if method.is_empty() || target.is_empty() {
        return write_error(&mut client, 400, "Bad Request", "malformed proxy request");
    }

    if method.eq_ignore_ascii_case("CONNECT") {
        let Some((host, port)) = parse_host_port(target, 443) else {
            return write_error(&mut client, 400, "Bad Request", "CONNECT target must be host:port");
        };
        let opened = match &upstream {
            ProxyTarget::Socks(socks) => socks_connect(socks, &host, port).map(|stream| (stream, Vec::new())),
            ProxyTarget::Http { host: proxy_host, port: proxy_port } => {
                open_http_connect(proxy_host, *proxy_port, &host, port)
            }
        };
        let (mut remote, pending) = match opened {
            Ok(opened) => opened,
            Err(reason) => return write_error(&mut client, 502, "Bad Gateway", &reason),
        };
        let _ = client.set_read_timeout(None);
        let _ = client.set_write_timeout(None);
        client.write_all(b"HTTP/1.1 200 Connection Established\r\nProxy-Agent: skuycode-router-bridge\r\n\r\n")?;
        if !pending.is_empty() {
            client.write_all(&pending)?;
        }
        if !rest.is_empty() {
            remote.write_all(&rest)?;
        }
        relay(client, remote);
        return Ok(());
    }

    let Some((host, port, origin)) = parse_absolute_uri(target) else {
        return write_error(
            &mut client,
            400,
            "Bad Request",
            "plain HTTP proxy requests must use an absolute http:// URL",
        );
    };
    let (mut remote, form_target) = match &upstream {
        ProxyTarget::Socks(socks) => match socks_connect(socks, &host, port) {
            Ok(stream) => (stream, origin.as_str()),
            Err(reason) => return write_error(&mut client, 502, "Bad Gateway", &reason),
        },
        ProxyTarget::Http { host: proxy_host, port: proxy_port } => {
            match connect_proxy(proxy_host, *proxy_port, "HTTP proxy") {
                Ok(stream) => (stream, target),
                Err(reason) => return write_error(&mut client, 502, "Bad Gateway", &reason),
            }
        }
    };
    let mut rebuilt = String::with_capacity(head.len() + 32);
    rebuilt.push_str(method);
    rebuilt.push(' ');
    rebuilt.push_str(form_target);
    rebuilt.push(' ');
    rebuilt.push_str(version);
    rebuilt.push_str("\r\n");
    for line in lines {
        if line.is_empty() {
            continue;
        }
        let name = line.split(':').next().unwrap_or("").trim().to_ascii_lowercase();
        if matches!(
            name.as_str(),
            "proxy-connection" | "proxy-authorization" | "proxy-authenticate" | "connection" | "keep-alive"
        ) {
            continue;
        }
        rebuilt.push_str(line);
        rebuilt.push_str("\r\n");
    }
    rebuilt.push_str("Connection: close\r\n\r\n");
    let _ = client.set_read_timeout(None);
    let _ = client.set_write_timeout(None);
    remote.write_all(rebuilt.as_bytes())?;
    if !rest.is_empty() {
        remote.write_all(&rest)?;
    }
    relay(client, remote);
    Ok(())
}

/// Opens a `CONNECT` tunnel through an upstream HTTP proxy (Cloudflare WARP's local proxy),
/// returning the connected stream and any bytes the upstream already sent after its response head.
fn open_http_connect(
    proxy_host: &str,
    proxy_port: u16,
    host: &str,
    port: u16,
) -> Result<(TcpStream, Vec<u8>), String> {
    let mut stream = connect_proxy(proxy_host, proxy_port, "HTTP proxy")?;
    let _ = stream.set_read_timeout(Some(HANDSHAKE_TIMEOUT));
    let _ = stream.set_write_timeout(Some(HANDSHAKE_TIMEOUT));
    let request = format!(
        "CONNECT {host}:{port} HTTP/1.1\r\nHost: {host}:{port}\r\nProxy-Connection: Keep-Alive\r\n\r\n"
    );
    stream
        .write_all(request.as_bytes())
        .map_err(|err| format!("HTTP proxy failed while requesting the tunnel: {err}"))?;
    let head = read_head(&mut stream)
        .map_err(|err| format!("HTTP proxy failed while reading the tunnel reply: {err}"))?
        .ok_or_else(|| "HTTP proxy closed the connection before answering CONNECT".to_owned())?;
    let text = String::from_utf8_lossy(&head.0);
    let status_line = text.lines().next().unwrap_or("");
    let status = status_line.split_whitespace().nth(1).unwrap_or("");
    if status != "200" {
        return Err(format!("HTTP proxy refused the tunnel (HTTP {})", if status.is_empty() { "?" } else { status }));
    }
    let _ = stream.set_read_timeout(None);
    let _ = stream.set_write_timeout(None);
    Ok((stream, head.1))
}

fn relay(client: TcpStream, remote: TcpStream) {
    let _ = client.set_read_timeout(Some(RELAY_IDLE_TIMEOUT));
    let _ = client.set_write_timeout(Some(RELAY_IDLE_TIMEOUT));
    let _ = remote.set_read_timeout(Some(RELAY_IDLE_TIMEOUT));
    let _ = remote.set_write_timeout(Some(RELAY_IDLE_TIMEOUT));
    let (Ok(mut client_read), Ok(mut remote_read)) = (client.try_clone(), remote.try_clone()) else {
        return;
    };
    let mut client_write = client;
    let mut remote_write = remote;
    let up = thread::Builder::new()
        .name("skuycode-router-bridge-up".into())
        .spawn(move || {
            let _ = io::copy(&mut client_read, &mut remote_write);
            let _ = remote_write.shutdown(Shutdown::Write);
        });
    let _ = io::copy(&mut remote_read, &mut client_write);
    let _ = client_write.shutdown(Shutdown::Write);
    if let Ok(handle) = up {
        let _ = handle.join();
    }
}

/// Reads the request head (up to and excluding `\r\n\r\n`) plus any bytes already buffered
/// after it. Returns `None` when the client closed before sending a complete head.
fn read_head(client: &mut TcpStream) -> io::Result<Option<(Vec<u8>, Vec<u8>)>> {
    let mut buf: Vec<u8> = Vec::with_capacity(1024);
    let mut chunk = [0u8; 4096];
    loop {
        if let Some(pos) = buf.windows(4).position(|window| window == b"\r\n\r\n") {
            let rest = buf.split_off(pos + 4);
            buf.truncate(pos);
            return Ok(Some((buf, rest)));
        }
        if buf.len() > MAX_HEAD {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "request head too large"));
        }
        match client.read(&mut chunk) {
            Ok(0) => return Ok(None),
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
            Err(err) => return Err(err),
        }
    }
}

fn write_error(client: &mut TcpStream, code: u16, reason: &str, message: &str) -> io::Result<()> {
    let clean: String = message
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let clean = clean.trim();
    let _ = client.set_write_timeout(Some(Duration::from_secs(5)));
    write!(
        client,
        "HTTP/1.1 {code} {reason}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{clean}",
        clean.len()
    )?;
    client.flush()?;
    // On Windows closing a socket right after a short error reply can reset the connection
    // before the peer reads the body; finish the write side first so fail-closed 502s arrive whole.
    let _ = client.shutdown(Shutdown::Write);
    Ok(())
}

/// Reads bytes from a stream until `want` bytes are collected; returns a user-facing error.
fn read_exact(stream: &mut TcpStream, want: usize, what: &str) -> Result<Vec<u8>, String> {
    let mut buf = vec![0u8; want];
    stream
        .read_exact(&mut buf)
        .map_err(|err| format!("SOCKS5 proxy failed while {what}: {err}"))?;
    Ok(buf)
}

fn connect_proxy(host: &str, port: u16, label: &str) -> Result<TcpStream, String> {
    let addrs: Vec<SocketAddr> = (host, port)
        .to_socket_addrs()
        .map_err(|err| format!("could not resolve {label} host '{host}': {err}"))?
        .collect();
    if addrs.is_empty() {
        return Err(format!("{label} host '{host}' did not resolve to an address"));
    }
    let mut last_error = String::new();
    for addr in addrs {
        match TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT) {
            Ok(stream) => return Ok(stream),
            Err(err) => last_error = format!("{addr}: {err}"),
        }
    }
    Err(format!("could not connect to the {label} at {host}:{port} ({last_error})"))
}

/// Opens a TCP tunnel to `host:port` through the upstream SOCKS5 proxy.
fn socks_connect(upstream: &SocksUpstream, host: &str, port: u16) -> Result<TcpStream, String> {
    let mut stream = connect_proxy(&upstream.host, upstream.port, "SOCKS5 proxy")?;
    let _ = stream.set_read_timeout(Some(HANDSHAKE_TIMEOUT));
    let _ = stream.set_write_timeout(Some(HANDSHAKE_TIMEOUT));

    // Greeting: offer no-auth, plus username/password when credentials are configured.
    let offer_userpass = upstream.username.is_some();
    let mut greeting = vec![0x05u8];
    if offer_userpass {
        greeting.extend_from_slice(&[0x02, 0x00, 0x02]);
    } else {
        greeting.extend_from_slice(&[0x01, 0x00]);
    }
    stream
        .write_all(&greeting)
        .map_err(|err| format!("SOCKS5 proxy failed during greeting: {err}"))?;
    let choice = read_exact(&mut stream, 2, "reading the authentication choice")?;
    if choice[0] != 0x05 {
        return Err(format!("the upstream proxy did not answer as SOCKS5 (version {:#x})", choice[0]));
    }
    match choice[1] {
        0x00 => {}
        0x02 if offer_userpass => {
            let username = upstream.username.clone().unwrap_or_default();
            let password = upstream.password.clone().unwrap_or_default();
            if username.len() > 255 || password.len() > 255 {
                return Err("SOCKS5 username or password is longer than 255 bytes".into());
            }
            let mut auth = Vec::with_capacity(3 + username.len() + password.len());
            auth.push(0x01);
            auth.push(username.len() as u8);
            auth.extend_from_slice(username.as_bytes());
            auth.push(password.len() as u8);
            auth.extend_from_slice(password.as_bytes());
            stream
                .write_all(&auth)
                .map_err(|err| format!("SOCKS5 proxy failed during authentication: {err}"))?;
            let reply = read_exact(&mut stream, 2, "reading the authentication result")?;
            if reply[1] != 0x00 {
                return Err(format!(
                    "the SOCKS5 proxy rejected the username/password (status {:#x})",
                    reply[1]
                ));
            }
        }
        0xff => return Err("the SOCKS5 proxy rejected all offered authentication methods".into()),
        other => return Err(format!("the SOCKS5 proxy chose unsupported auth method {other:#x}")),
    }

    // CONNECT request with the hostname left for the proxy to resolve where possible.
    let mut request = vec![0x05u8, 0x01, 0x00];
    if let Ok(ipv4) = host.parse::<Ipv4Addr>() {
        request.push(0x01);
        request.extend_from_slice(&ipv4.octets());
    } else if let Ok(ipv6) = host.parse::<Ipv6Addr>() {
        request.push(0x04);
        request.extend_from_slice(&ipv6.octets());
    } else {
        if host.len() > 255 {
            return Err("the destination hostname is longer than 255 bytes".into());
        }
        request.push(0x03);
        request.push(host.len() as u8);
        request.extend_from_slice(host.as_bytes());
    }
    request.extend_from_slice(&port.to_be_bytes());
    stream
        .write_all(&request)
        .map_err(|err| format!("SOCKS5 proxy failed while requesting the connection: {err}"))?;
    let reply = read_exact(&mut stream, 4, "reading the connection reply")?;
    if reply[0] != 0x05 {
        return Err(format!("the SOCKS5 proxy sent an unexpected reply version {:#x}", reply[0]));
    }
    if reply[1] != 0x00 {
        return Err(format!(
            "the SOCKS5 proxy could not connect to {host}:{port} ({})",
            socks_reply_reason(reply[1])
        ));
    }
    let skip = match reply[3] {
        0x01 => 4 + 2,
        0x04 => 16 + 2,
        0x03 => {
            let len = read_exact(&mut stream, 1, "reading the bound address length")?[0] as usize;
            len + 2
        }
        other => return Err(format!("the SOCKS5 proxy replied with unknown address type {other:#x}")),
    };
    let _ = read_exact(&mut stream, skip, "reading the bound address")?;
    let _ = stream.set_read_timeout(None);
    let _ = stream.set_write_timeout(None);
    Ok(stream)
}

fn socks_reply_reason(code: u8) -> &'static str {
    match code {
        0x01 => "general failure",
        0x02 => "connection not allowed by ruleset",
        0x03 => "network unreachable",
        0x04 => "host unreachable",
        0x05 => "connection refused",
        0x06 => "TTL expired",
        0x07 => "command not supported",
        0x08 => "address type not supported",
        _ => "unknown error",
    }
}

fn parse_host_port(text: &str, default_port: u16) -> Option<(String, u16)> {
    if let Some(rest) = text.strip_prefix('[') {
        let end = rest.find(']')?;
        let host = &rest[..end];
        if host.is_empty() {
            return None;
        }
        let after = &rest[end + 1..];
        let port = if after.is_empty() {
            default_port
        } else {
            after.strip_prefix(':')?.parse().ok().filter(|p: &u16| *p != 0)?
        };
        return Some((host.to_owned(), port));
    }
    match text.rsplit_once(':') {
        Some((host, port)) if !host.is_empty() && !host.contains(':') => {
            let port = port.parse().ok().filter(|p: &u16| *p != 0)?;
            Some((host.to_owned(), port))
        }
        Some(_) => None,
        None if !text.is_empty() => Some((text.to_owned(), default_port)),
        None => None,
    }
}

/// Splits an absolute `http://host[:port]/path?query` request target into host, port and the
/// origin-form path (`/path?query`). Only plain `http://` is forwarded without `CONNECT`.
fn parse_absolute_uri(target: &str) -> Option<(String, u16, String)> {
    let rest = target.strip_prefix("http://").or_else(|| target.strip_prefix("HTTP://"))?;
    let split = rest.find(['/', '?']).unwrap_or(rest.len());
    let authority = &rest[..split];
    let tail = &rest[split..];
    let authority = authority.rsplit('@').next().unwrap_or(authority);
    let (host, port) = parse_host_port(authority, 80)?;
    let origin = if tail.is_empty() {
        "/".to_owned()
    } else if tail.starts_with('?') {
        format!("/{tail}")
    } else {
        tail.to_owned()
    };
    Some((host, port, origin))
}
