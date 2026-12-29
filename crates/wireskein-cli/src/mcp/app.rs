//! The desktop app's automation API as the MCP server asks it (docs/interface.md §7.1; Python's
//! `wireskein.gui_remote`): HTTP on the loopback with the token of the app's token file.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::time::Duration;
use wireskein_io::j::{J, py_str};

/// Why a request has no answer.
pub enum No {
    /// no app serving, as its token file says
    NotServing(String),
    /// the app refused it, or could not do it
    Refused(u16, String),
    /// nothing answered
    Gone(String),
}

impl No {
    /// In words, as a tool's error.
    pub fn said(self) -> String {
        match self {
            No::NotServing(m) => m,
            No::Refused(status, m) => format!("the app refused it ({status}): {m}"),
            No::Gone(e) => format!("the app does not answer ({e}): is `wireskein-gui --listen` running?"),
        }
    }
}

/// Where the app writes its URL and token: WIRESKEIN_GUI_REMOTE, else gui-remote.json beside its gui.json.
fn token_file() -> Option<PathBuf> {
    match std::env::var_os("WIRESKEIN_GUI_REMOTE").filter(|v| !v.is_empty()) {
        Some(p) => Some(p.into()),
        None => Some(wireskein_capture::driver::wireskein_dir()?.join("gui-remote.json")),
    }
}

/// The app's URL and token, from its token file.
fn served(file: Option<&Path>) -> Result<(String, String), No> {
    let p = file.map(Path::to_path_buf).or_else(token_file).unwrap_or_default();
    let text = std::fs::read_to_string(&p).map_err(|e| {
        No::NotServing(match e.kind() {
            std::io::ErrorKind::NotFound => format!(
                "the desktop app is not serving its API ({}: no token file (start the app with `wireskein-gui \
                 --listen`, or Settings -> Automation API))",
                p.display()
            ),
            _ => format!("the app's token file could not be read: {e}; start `wireskein-gui --listen`"),
        })
    })?;
    let doc = J::parse(&text).unwrap_or_default();
    match (doc.get("url").s(), doc.get("token").s()) {
        (Some(url), Some(token)) => Ok((url.trim_end_matches('/').to_string(), token.to_string())),
        _ => Err(No::NotServing(format!(
            "the app's token file could not be read: {}: no url and token; start `wireskein-gui --listen`",
            p.display()
        ))),
    }
}

/// A text as a query's value holds it (`urllib.parse.quote(text, safe="")`).
pub fn quoted(text: &str) -> String {
    let mut out = String::new();
    for b in text.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_' | b'.' | b'-' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// A request's query: those of Null left out, a list its items with commas.
fn query_of(query: &[(&str, J)]) -> String {
    let given = query.iter().filter(|(_, v)| !v.is_null()).map(|(k, v)| {
        let v = match v {
            J::List(all) => all.iter().map(py_str).collect::<Vec<_>>().join(","),
            v => py_str(v),
        };
        format!("{k}={}", quoted(&v))
    });
    given.collect::<Vec<_>>().join("&")
}

/// One request: its answer's bytes and their type. The token file is read each time: the app started again has
/// another port and token.
pub fn raw(
    file: Option<&Path>,
    method: &str,
    path: &str,
    query: &[(&str, J)],
    body: Option<&J>,
    timeout: f64,
) -> Result<(Vec<u8>, String), No> {
    let (url, token) = served(file)?;
    let gone = |e: std::io::Error| No::Gone(e.to_string());
    let host = url.strip_prefix("http://").unwrap_or(&url);
    let to = host
        .to_socket_addrs()
        .map_err(gone)?
        .next()
        .ok_or_else(|| No::Gone(format!("{url}: no address")))?;
    let wait = Duration::from_secs_f64(timeout.clamp(0.001, 1e6));
    let mut s = TcpStream::connect_timeout(&to, wait).map_err(gone)?;
    s.set_read_timeout(Some(wait)).map_err(gone)?;
    s.set_write_timeout(Some(wait)).map_err(gone)?;
    let q = query_of(query);
    let at = if q.is_empty() {
        path.to_string()
    } else {
        format!("{path}?{q}")
    };
    let body = body.map(J::dumps);
    let mut head =
        format!("{method} {at} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\nAuthorization: Bearer {token}\r\n");
    if let Some(b) = &body {
        head.push_str(&format!(
            "Content-Type: application/json\r\nContent-Length: {}\r\n",
            b.len()
        ));
    }
    head.push_str("\r\n");
    head.push_str(body.as_deref().unwrap_or(""));
    s.write_all(head.as_bytes()).map_err(gone)?;
    let (status, kind, data) = answer(BufReader::new(s)).map_err(gone)?;
    if (200..300).contains(&status) {
        return Ok((data, kind));
    }
    let text = String::from_utf8_lossy(&data).into_owned();
    let said = match J::parse(&text) {
        Ok(d @ J::Dict(_)) => d.get("error").s().unwrap_or("").to_string(),
        _ => text,
    };
    Err(No::Refused(status, said))
}

/// An HTTP answer: its status, its Content-Type and its body.
fn answer(mut r: impl BufRead) -> std::io::Result<(u16, String, Vec<u8>)> {
    let bad = |m: &str| std::io::Error::new(std::io::ErrorKind::InvalidData, m.to_string());
    let mut line = String::new();
    r.read_line(&mut line)?;
    let status = (line.split_whitespace().nth(1))
        .and_then(|x| x.parse().ok())
        .ok_or_else(|| bad("no HTTP answer"))?;
    let (mut kind, mut size) = (String::new(), None);
    loop {
        line.clear();
        if r.read_line(&mut line)? == 0 || line.trim().is_empty() {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            match k.to_ascii_lowercase().as_str() {
                "content-type" => kind = v.trim().to_string(),
                "content-length" => size = v.trim().parse::<u64>().ok(),
                _ => {}
            }
        }
    }
    let mut data = vec![];
    match size {
        Some(n) => {
            r.take(n).read_to_end(&mut data)?;
            if (data.len() as u64) < n {
                return Err(bad("the answer was cut short"));
            }
        }
        None => {
            r.read_to_end(&mut data)?;
        }
    }
    Ok((status, kind, data))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_query_and_an_answer() {
        let q = [
            ("tab", J::from(0i64)),
            ("t0", J::Null),
            ("from", J::from("1 ms")),
            ("lines", J::from(vec!["clk", "d/0"])),
            ("timeout", J::from(1.0)),
        ];
        assert_eq!(query_of(&q), "tab=0&from=1%20ms&lines=clk%2Cd%2F0&timeout=1.0");
        let got = answer(&b"HTTP/1.1 422 No\r\ncontent-type: application/json\r\nContent-Length: 2\r\n\r\n{}x"[..]);
        assert_eq!(got.unwrap(), (422, "application/json".into(), b"{}".to_vec()));
        assert!(answer(&b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\n{}"[..]).is_err());
        assert!(answer(&b""[..]).is_err());
    }
}
