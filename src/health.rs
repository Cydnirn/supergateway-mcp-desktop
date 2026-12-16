//! Health probes. `ActiveState == "active"` only means systemd spawned the
//! process; these answer whether it actually works.
//!
//! Every socket here has a timeout (CONTRACTS invariant 4) so a hung port cannot
//! stall the UI.

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

pub const GATEWAY_ADDR: &str = "127.0.0.1:8080";
pub const FRONT_ADDR: &str = "127.0.0.1:8443";
pub const PUBLIC_URL: &str = "https://makoto.tail6f7724.ts.net/mcp";
const PROBE_TIMEOUT: Duration = Duration::from_millis(1500);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Health {
    /// TCP accepted and `/healthz` answered 200.
    Ok,
    /// TCP accepted, endpoint answered but not 200.
    Bad(String),
    /// Nothing listening.
    Down,
    /// Timed out, or the connection was refused mid-request.
    Unreachable(String),
}

impl Health {
    pub fn label(&self) -> String {
        match self {
            Health::Ok => "healthy".into(),
            Health::Bad(why) => format!("bad: {why}"),
            Health::Down => "not listening".into(),
            Health::Unreachable(why) => format!("unreachable: {why}"),
        }
    }
    pub fn is_ok(&self) -> bool {
        matches!(self, Health::Ok)
    }
}

/// GET `/healthz` over plain HTTP on a loopback port, with timeouts on connect,
/// read and write. Written by hand because a single probe does not justify an
/// HTTP client dependency.
pub fn probe(addr: &str, path: &str) -> Health {
    let Ok(sockaddr) = addr.to_socket_addrs().ok().and_then(|mut it| it.next()).ok_or(()) else {
        return Health::Unreachable("bad address".into());
    };

    let mut stream = match TcpStream::connect_timeout(&sockaddr, PROBE_TIMEOUT) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::ConnectionRefused => return Health::Down,
        Err(e) => return Health::Unreachable(e.to_string()),
    };
    let _ = stream.set_read_timeout(Some(PROBE_TIMEOUT));
    let _ = stream.set_write_timeout(Some(PROBE_TIMEOUT));

    let req = format!(
        "GET {path} HTTP/1.0\r\nHost: {addr}\r\nConnection: close\r\nUser-Agent: supergateway-mcp-desktop\r\n\r\n"
    );
    if let Err(e) = stream.write_all(req.as_bytes()) {
        return Health::Unreachable(e.to_string());
    }

    let mut buf = Vec::with_capacity(512);
    if let Err(e) = stream.take(4096).read_to_end(&mut buf) {
        return Health::Unreachable(e.to_string());
    }
    let text = String::from_utf8_lossy(&buf);
    let Some(status_line) = text.lines().next() else {
        return Health::Bad("empty response".into());
    };
    // "HTTP/1.0 200 OK"
    let code = status_line.split_whitespace().nth(1).unwrap_or("");
    if code == "200" {
        Health::Ok
    } else if code.is_empty() {
        Health::Bad("malformed response".into())
    } else {
        Health::Bad(format!("HTTP {code}"))
    }
}

pub fn gateway() -> Health {
    probe(GATEWAY_ADDR, "/healthz")
}

pub fn front() -> Health {
    probe(FRONT_ADDR, "/healthz")
}

/// Is the public ingress configured? Reads `tailscale serve status` rather than
/// probing the public URL, so no request leaves this machine.
pub fn public_ingress() -> PublicIngress {
    let out = std::process::Command::new("tailscale")
        .args(["serve", "status"])
        .output();
    match out {
        Ok(o) => {
            let text = String::from_utf8_lossy(&o.stdout);
            if text.contains("No serve config") || text.trim().is_empty() {
                PublicIngress::NotConfigured
            } else if text.contains("127.0.0.1:8443") {
                PublicIngress::Served
            } else {
                PublicIngress::Other(text.lines().next().unwrap_or("").trim().to_string())
            }
        }
        Err(_) => PublicIngress::Unknown("tailscale not installed".into()),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PublicIngress {
    Served,
    NotConfigured,
    Unknown(String),
    Other(String),
}

impl PublicIngress {
    pub fn label(&self) -> String {
        match self {
            PublicIngress::Served => "published".into(),
            PublicIngress::NotConfigured => "not published".into(),
            PublicIngress::Unknown(why) => format!("unknown: {why}"),
            PublicIngress::Other(t) => t.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_line_parsing_accepts_200_only() {
        // The parser is exercised through a real probe elsewhere; this pins the
        // slice it depends on.
        let line = "HTTP/1.1 200 OK";
        assert_eq!(line.split_whitespace().nth(1), Some("200"));
        let line = "HTTP/1.1 503 Service Unavailable";
        assert_eq!(line.split_whitespace().nth(1), Some("503"));
    }

    #[test]
    fn closed_port_reports_down() {
        // Port 9 (discard) is almost never listening; connect is refused fast.
        let h = probe("127.0.0.1:9", "/healthz");
        assert!(
            matches!(h, Health::Down | Health::Unreachable(_)),
            "unexpected {h:?}"
        );
    }
}
