//! Minimal Tor control-port client: authenticates and sends `SIGNAL NEWNYM`.
//!
//! Authentication is attempted in order: the configured password (`AUTHENTICATE "<password>"`),
//! empty authentication (`AUTHENTICATE`), then cookie authentication using the cookie path
//! advertised by `PROTOCOLINFO 1` (with common fallback locations). Cookie auth sends the hex
//! cookie bytes, which Tor accepts under the `COOKIE` method.

use std::io::{BufRead, BufReader, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::PathBuf;
use std::time::Duration;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
const IO_TIMEOUT: Duration = Duration::from_secs(6);
const MAX_REPLY_LINES: usize = 200;

struct Session {
    writer: TcpStream,
    reader: BufReader<TcpStream>,
}

impl Session {
    fn connect(port: u16) -> Result<Self, String> {
        if port == 0 {
            return Err("The Tor control port is not set.".into());
        }
        let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
        let stream = TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT)
            .map_err(|err| format!("control port 127.0.0.1:{port} is not reachable ({err})"))?;
        let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
        let _ = stream.set_write_timeout(Some(IO_TIMEOUT));
        let reader_stream = stream
            .try_clone()
            .map_err(|err| format!("could not set up the control connection: {err}"))?;
        Ok(Self { writer: stream, reader: BufReader::new(reader_stream) })
    }

    fn command(&mut self, line: &str) -> Result<Vec<String>, String> {
        self.writer
            .write_all(line.as_bytes())
            .and_then(|()| self.writer.write_all(b"\r\n"))
            .and_then(|()| self.writer.flush())
            .map_err(|err| format!("could not send a command to Tor: {err}"))?;
        let mut lines: Vec<String> = Vec::new();
        loop {
            let mut raw = String::new();
            let read = self
                .reader
                .read_line(&mut raw)
                .map_err(|err| format!("could not read Tor's reply: {err}"))?;
            if read == 0 {
                return Err("Tor closed the control connection before replying".into());
            }
            let line = raw.trim_end_matches(['\r', '\n']).to_owned();
            let done = line.len() == 3 || (line.len() > 3 && line.as_bytes()[3] == b' ');
            lines.push(line);
            if done || lines.len() >= MAX_REPLY_LINES {
                return Ok(lines);
            }
        }
    }
}

fn reply_ok(lines: &[String]) -> bool {
    lines.last().is_some_and(|line| line.starts_with("250"))
}

fn reply_summary(lines: &[String]) -> String {
    lines
        .iter()
        .map(|line| line.trim_start_matches(|c: char| c.is_ascii_digit() || c == '-' || c == '+' || c == ' '))
        .collect::<Vec<_>>()
        .join("; ")
}

fn escape_password(password: &str) -> String {
    let mut out = String::with_capacity(password.len());
    for ch in password.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\r' | '\n' => {}
            other => out.push(other),
        }
    }
    out
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

/// Sends `SIGNAL NEWNYM` on Tor's control port `port`.
///
/// `password` may be empty; authentication falls back to empty auth and then cookie files.
pub fn newnym(port: u16, password: &str) -> Result<(), String> {
    let mut session: Option<Session> = None;
    let mut failures: Vec<String> = Vec::new();

    if !password.is_empty() {
        match Session::connect(port).and_then(|mut s| {
            let lines = s.command(&format!("AUTHENTICATE \"{}\"", escape_password(password)))?;
            if reply_ok(&lines) {
                session = Some(s);
                Ok(())
            } else {
                Err(format!("password rejected: {}", reply_summary(&lines)))
            }
        }) {
            Ok(()) => {}
            Err(err) => failures.push(format!("password auth failed ({err})")),
        }
    }

    if session.is_none() {
        match Session::connect(port).and_then(|mut s| {
            let lines = s.command("AUTHENTICATE")?;
            if reply_ok(&lines) {
                session = Some(s);
                Ok(())
            } else {
                Err(format!("empty auth rejected: {}", reply_summary(&lines)))
            }
        }) {
            Ok(()) => {}
            Err(err) => failures.push(format!("empty auth failed ({err})")),
        }
    }

    if session.is_none() {
        match auth_with_cookie(port) {
            Ok(s) => session = Some(s),
            Err(err) => failures.push(format!("cookie auth failed ({err})")),
        }
    }

    let Some(mut session) = session else {
        let detail = if failures.is_empty() {
            "no authentication method was available".to_owned()
        } else {
            failures.join("; ")
        };
        return Err(format!(
            "Tor control port 127.0.0.1:{port} refused authentication ({detail}). Enable the control port and set torPassword if it requires a password."
        ));
    };
    let lines = session.command("SIGNAL NEWNYM")?;
    if reply_ok(&lines) {
        Ok(())
    } else {
        Err(format!("Tor refused the new-circuit signal: {}", reply_summary(&lines)))
    }
}

fn auth_with_cookie(port: u16) -> Result<Session, String> {
    let mut session = Session::connect(port)?;
    let info = session.command("PROTOCOLINFO 1").unwrap_or_default();
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(path) = parse_cookie_file(&info) {
        candidates.push(PathBuf::from(path));
    }
    for path in default_cookie_paths() {
        if !candidates.contains(&path) {
            candidates.push(path);
        }
    }
    let mut problems: Vec<String> = Vec::new();
    for path in candidates {
        let bytes = match std::fs::read(&path) {
            Ok(bytes) if !bytes.is_empty() => bytes,
            Ok(_) => {
                problems.push(format!("{} is empty", path.display()));
                continue;
            }
            Err(err) => {
                problems.push(format!("{}: {err}", path.display()));
                continue;
            }
        };
        let lines = session.command(&format!("AUTHENTICATE {}", hex_encode(&bytes)))?;
        if reply_ok(&lines) {
            return Ok(session);
        }
        problems.push(format!("{}: {}", path.display(), reply_summary(&lines)));
    }
    Err(if problems.is_empty() {
        "no control cookie file was found".to_owned()
    } else {
        problems.join("; ")
    })
}

/// Parses `COOKIE_FILE="..."` from a `PROTOCOLINFO` reply (quoted with backslash escapes).
fn parse_cookie_file(lines: &[String]) -> Option<String> {
    for line in lines {
        let Some(start) = line.find("COOKIE_FILE=\"") else { continue };
        let rest = &line[start + "COOKIE_FILE=\"".len()..];
        let mut out = String::new();
        let mut chars = rest.chars();
        while let Some(ch) = chars.next() {
            match ch {
                '\\' => {
                    if let Some(next) = chars.next() {
                        out.push(next);
                    }
                }
                '"' => return Some(out),
                other => out.push(other),
            }
        }
    }
    None
}

fn default_cookie_paths() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    #[cfg(windows)]
    {
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            let local = PathBuf::from(local);
            paths.push(local.join("Tor Browser").join("Browser").join("TorBrowser").join("Data").join("Tor").join("control_auth_cookie"));
            paths.push(local.join("Tor Browser").join("Browser").join("TorBrowser").join("Tor").join("control_auth_cookie"));
        }
        if let Some(appdata) = std::env::var_os("APPDATA") {
            let appdata = PathBuf::from(appdata);
            paths.push(appdata.join("tor").join("data").join("control_auth_cookie"));
            paths.push(appdata.join("tor").join("control_auth_cookie"));
        }
    }
    #[cfg(not(windows))]
    {
        if let Some(home) = std::env::var_os("HOME") {
            let home = PathBuf::from(home);
            paths.push(home.join(".tor").join("control_auth_cookie"));
            paths.push(home.join("Library").join("Application Support").join("TorBrowser").join("Data").join("Tor").join("control_auth_cookie"));
        }
        for fixed in [
            "/var/run/tor/control.authcookie",
            "/run/tor/control.authcookie",
            "/var/lib/tor/control_auth_cookie",
            "/usr/local/var/lib/tor/control_auth_cookie",
            "/opt/homebrew/var/lib/tor/control_auth_cookie",
        ] {
            paths.push(PathBuf::from(fixed));
        }
    }
    paths
}
