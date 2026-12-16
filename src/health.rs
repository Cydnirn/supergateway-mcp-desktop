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
    parse_http_status(&String::from_utf8_lossy(&buf))
}

/// Classify a raw HTTP response by its status line. Pure so it can be tested
/// without opening a socket.
pub fn parse_http_status(text: &str) -> Health {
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

/// Run the blocking loopback probe off the async runtime's worker thread.
#[allow(dead_code)] // wired in Wave 2 ui-overhaul
pub async fn gateway_async() -> Health {
    tokio::task::spawn_blocking(gateway)
        .await
        .unwrap_or_else(|e| Health::Unreachable(format!("probe task failed: {e}")))
}

/// Run the blocking loopback probe off the async runtime's worker thread.
#[allow(dead_code)] // wired in Wave 2 ui-overhaul
pub async fn front_async() -> Health {
    tokio::task::spawn_blocking(front)
        .await
        .unwrap_or_else(|e| Health::Unreachable(format!("probe task failed: {e}")))
}

/// Interpret `tailscale serve status` stdout. Pure so parsing is tested without
/// spawning a process.
pub fn parse_tailscale_status(stdout: &str) -> PublicIngress {
    if stdout.contains("No serve config") || stdout.trim().is_empty() {
        PublicIngress::NotConfigured
    } else if stdout.contains("127.0.0.1:8443") {
        PublicIngress::Served
    } else {
        PublicIngress::Other(stdout.lines().next().unwrap_or("").trim().to_string())
    }
}

/// Is the public ingress configured? Reads `tailscale serve status` rather than
/// probing the public URL, so no request leaves this machine.
pub fn public_ingress() -> PublicIngress {
    let out = std::process::Command::new("tailscale")
        .args(["serve", "status"])
        .output();
    match out {
        Ok(o) => parse_tailscale_status(&String::from_utf8_lossy(&o.stdout)),
        Err(_) => PublicIngress::Unknown("tailscale not installed".into()),
    }
}

/// Async ingress check with a hard 2 s timeout; the child is killed if the
/// timeout drops the future. Never blocks a runtime worker or the UI thread.
#[allow(dead_code)] // wired in Wave 2 ui-overhaul
pub async fn public_ingress_async() -> PublicIngress {
    let fut = async {
        tokio::process::Command::new("tailscale")
            .args(["serve", "status"])
            .kill_on_drop(true)
            .output()
            .await
    };
    match tokio::time::timeout(Duration::from_secs(2), fut).await {
        Ok(Ok(o)) => parse_tailscale_status(&String::from_utf8_lossy(&o.stdout)),
        Ok(Err(_)) => PublicIngress::Unknown("tailscale not installed".into()),
        Err(_) => PublicIngress::Unknown("tailscale status timed out".into()),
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
    fn parse_http_status_accepts_200_only() {
        assert_eq!(parse_http_status("HTTP/1.1 200 OK\r\n\r\n"), Health::Ok);
        assert_eq!(parse_http_status("HTTP/1.0 200 OK"), Health::Ok);
        assert_eq!(
            parse_http_status("HTTP/1.1 503 Service Unavailable\r\n\r\n"),
            Health::Bad("HTTP 503".into())
        );
        assert_eq!(
            parse_http_status(""),
            Health::Bad("empty response".into())
        );
        assert_eq!(
            parse_http_status("garbage"),
            Health::Bad("malformed response".into())
        );
    }

    #[test]
    fn parse_tailscale_status_classifies_output() {
        assert_eq!(
            parse_tailscale_status(
                "https://makoto.tail6f7724.ts.net (tailnet only)\n|-- /mcp proxy 127.0.0.1:8443\n"
            ),
            PublicIngress::Served
        );
        assert_eq!(
            parse_tailscale_status("No serve config\n"),
            PublicIngress::NotConfigured
        );
        assert_eq!(parse_tailscale_status(""), PublicIngress::NotConfigured);
        assert_eq!(parse_tailscale_status("  \n\t"), PublicIngress::NotConfigured);
        assert_eq!(
            parse_tailscale_status("  unexpected first line  \nsecond line\n"),
            PublicIngress::Other("unexpected first line".into())
        );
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
