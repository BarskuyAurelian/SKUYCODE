//! Zero-dependency router helpers shared by the desktop app and SkuyRouter:
//!
//! - [`proxy`]: parse, redact and format user-supplied proxy URLs (`http`, `https`,
//!   `socks5`, `socks5h`).
//! - [`bridge`]: a loopback HTTP proxy that forwards `CONNECT` tunnels and plain absolute-URI
//!   HTTP requests through an upstream SOCKS5 proxy, so the bundled engine only ever needs
//!   `HTTP_PROXY=http://127.0.0.1:<port>`.

pub mod bridge;
pub mod proxy;
