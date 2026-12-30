//! As much of gRPC as a device's own server on this computer needs: one call with one answer, over HTTP/2 (`h2`)
//! without encryption, and the few forms of protobuf its messages use, written and read by hand (no generated code).

use bytes::Bytes;
use std::net::SocketAddr;
use std::time::Duration;
use tokio::net::TcpStream;
use wireskein_capture::talk;

/// Why a call gave no answer.
#[derive(Debug, Clone, PartialEq)]
pub enum Fault {
    /// nothing listens there
    Absent,
    /// the link broke, or what listens there is no gRPC server
    Link(String),
    /// the server's own refusal: its status and words
    Status(u32, String),
}

/// A connection to a server. Its runtime (current thread) must keep running for a call to go on.
pub struct Client {
    send: h2::client::SendRequest<Bytes>,
    authority: String,
}

fn link(e: impl std::fmt::Display) -> Fault {
    Fault::Link(e.to_string())
}

/// `%E3%81%82` as its bytes (gRPC's grpc-message).
fn percent(s: &[u8]) -> String {
    let mut out = vec![];
    let mut k = 0;
    while k < s.len() {
        let hex = (s[k] == b'%').then(|| s.get(k + 1..k + 3)).flatten();
        let byte = hex.and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok());
        out.push(byte.unwrap_or(s[k]));
        k += if byte.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The status in an answer's trailers (or headers, where it has no body): None when it is not there.
fn status(h: &http::HeaderMap) -> Option<Result<(), Fault>> {
    let code: u32 = h.get("grpc-status")?.to_str().ok()?.trim().parse().ok()?;
    let words = h.get("grpc-message").map(|m| percent(m.as_bytes())).unwrap_or_default();
    Some(if code == 0 {
        Ok(())
    } else {
        Err(Fault::Status(code, words))
    })
}

impl Client {
    pub async fn connect(at: SocketAddr, wait: Duration) -> Result<Client, Fault> {
        let s = match tokio::time::timeout(wait, TcpStream::connect(at)).await {
            Err(_) => return Err(Fault::Absent),
            Ok(Err(e)) if e.kind() == std::io::ErrorKind::ConnectionRefused => return Err(Fault::Absent),
            Ok(got) => got.map_err(link)?,
        };
        let _ = s.set_nodelay(true);
        let (send, conn) = h2::client::handshake(s).await.map_err(link)?;
        tokio::spawn(async move {
            let _ = conn.await;
        });
        Ok(Client {
            send,
            authority: at.to_string(),
        })
    }

    /// One call of `path` (`/package.Service/Method`) with one message, and its answer.
    pub async fn call(&self, path: &str, message: Vec<u8>) -> Result<Vec<u8>, Fault> {
        talk::note("saleae", path);
        talk::sent("saleae", &message);
        let got = self.called(path, message).await;
        match &got {
            Ok(b) => talk::came("saleae", b),
            Err(e) => talk::note("saleae", &format!("{e:?}")),
        }
        got
    }
    async fn called(&self, path: &str, message: Vec<u8>) -> Result<Vec<u8>, Fault> {
        let mut send = self.send.clone().ready().await.map_err(link)?;
        let req = http::Request::builder()
            .method("POST")
            .uri(format!("http://{}{path}", self.authority))
            .header("content-type", "application/grpc")
            .header("te", "trailers")
            .body(())
            .map_err(link)?;
        let (answer, mut body) = send.send_request(req, false).map_err(link)?;
        let mut framed = vec![0u8];
        framed.extend((message.len() as u32).to_be_bytes());
        framed.extend(message);
        body.send_data(framed.into(), true).map_err(link)?;
        let answer = answer.await.map_err(link)?;
        if answer.status() != 200 {
            return Err(Fault::Link(format!("HTTP status {}", answer.status().as_u16())));
        }
        if let Some(s) = status(answer.headers()) {
            s?;
        }
        let mut got = vec![];
        let mut data = answer.into_body();
        while let Some(b) = data.data().await {
            let b = b.map_err(link)?;
            let _ = data.flow_control().release_capacity(b.len());
            got.extend_from_slice(&b);
        }
        let trailers = data.trailers().await.map_err(link)?;
        trailers.as_ref().and_then(status).unwrap_or(Ok(()))?;
        let n = got
            .get(1..5)
            .map(|n| u32::from_be_bytes(n.try_into().expect("4 bytes")) as usize);
        match n.and_then(|n| got.get(5..5 + n)) {
            Some(m) if got[0] == 0 => Ok(m.to_vec()),
            _ => Err(Fault::Link("an answer that is not a whole gRPC message".into())),
        }
    }
}

/// A protobuf message being written: a field of its default (0, empty) is left out, as proto3 does.
#[derive(Debug, Clone, Default)]
pub struct Message(pub Vec<u8>);

fn varint(mut v: u64, out: &mut Vec<u8>) {
    while v >= 0x80 {
        out.push(v as u8 | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

impl Message {
    pub fn int(mut self, field: u32, v: u64) -> Message {
        if v != 0 {
            varint((field as u64) << 3, &mut self.0);
            varint(v, &mut self.0);
        }
        self
    }
    pub fn double(mut self, field: u32, v: f64) -> Message {
        if v != 0.0 {
            varint((field as u64) << 3 | 1, &mut self.0);
            self.0.extend(v.to_le_bytes());
        }
        self
    }
    /// A message, a text or packed numbers; there even when empty (a message that is there and says nothing).
    pub fn bytes(mut self, field: u32, v: &[u8]) -> Message {
        varint((field as u64) << 3 | 2, &mut self.0);
        varint(v.len() as u64, &mut self.0);
        self.0.extend(v);
        self
    }
    pub fn text(self, field: u32, v: &str) -> Message {
        if v.is_empty() {
            self
        } else {
            self.bytes(field, v.as_bytes())
        }
    }
    pub fn ints(self, field: u32, v: &[u32]) -> Message {
        let mut packed = vec![];
        v.iter().for_each(|x| varint(*x as u64, &mut packed));
        if v.is_empty() { self } else { self.bytes(field, &packed) }
    }
}

/// A field's value as it is on the wire.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Field<'a> {
    Int(u64),
    /// 8 bytes (a double's bits)
    Fixed(u64),
    Bytes(&'a [u8]),
}

impl<'a> Field<'a> {
    pub fn int(&self) -> u64 {
        match self {
            Field::Int(v) => *v,
            _ => 0,
        }
    }
    #[cfg(test)]
    pub fn double(&self) -> f64 {
        match self {
            Field::Fixed(v) => f64::from_bits(*v),
            _ => 0.0,
        }
    }
    pub fn bytes(&self) -> &'a [u8] {
        match self {
            Field::Bytes(b) => b,
            _ => &[],
        }
    }
    pub fn text(&self) -> String {
        String::from_utf8_lossy(self.bytes()).into_owned()
    }
}

fn take_varint(b: &mut &[u8]) -> Option<u64> {
    let mut v = 0u64;
    for k in 0..10 {
        let (x, rest) = b.split_first()?;
        *b = rest;
        v |= ((x & 0x7f) as u64).checked_shl(7 * k).unwrap_or(0);
        if x & 0x80 == 0 {
            return Some(v);
        }
    }
    None
}

/// A message's fields in order, up to where it is no message any more.
pub fn fields(mut b: &[u8]) -> Vec<(u32, Field<'_>)> {
    let mut out = vec![];
    while let Some(tag) = take_varint(&mut b) {
        let of = match tag & 7 {
            0 => take_varint(&mut b).map(Field::Int),
            1 => b.split_at_checked(8).map(|(v, rest)| {
                b = rest;
                Field::Fixed(u64::from_le_bytes(v.try_into().expect("8 bytes")))
            }),
            2 => take_varint(&mut b)
                .and_then(|n| b.split_at_checked(usize::try_from(n).ok()?))
                .map(|(v, rest)| {
                    b = rest;
                    Field::Bytes(v)
                }),
            5 => b.split_at_checked(4).map(|(v, rest)| {
                b = rest;
                Field::Int(u32::from_le_bytes(v.try_into().expect("4 bytes")) as u64)
            }),
            _ => None,
        };
        let Some(of) = of else { break };
        out.push(((tag >> 3) as u32, of));
    }
    out
}

/// The first field `n` of a message.
pub fn field(b: &[u8], n: u32) -> Option<Field<'_>> {
    fields(b).into_iter().find(|f| f.0 == n).map(|f| f.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_is_read_as_written() {
        let m = Message::default()
            .int(1, 300)
            .int(2, 0)
            .double(3, 1.5)
            .text(4, "F4241")
            .ints(5, &[0, 1, 200])
            .bytes(6, &[]);
        // (protobuf's own example: 300 is ac 02)
        assert_eq!(m.0[..3], [0x08, 0xac, 0x02]);
        let f = fields(&m.0);
        assert_eq!(f.iter().map(|x| x.0).collect::<Vec<_>>(), [1, 3, 4, 5, 6]);
        assert_eq!(
            (f[0].1.int(), f[1].1.double(), f[2].1.text()),
            (300, 1.5, "F4241".into())
        );
        assert_eq!(f[3].1.bytes(), [0, 1, 200, 1]);
        assert_eq!(field(&m.0, 6), Some(Field::Bytes(&[])));
    }

    #[test]
    fn a_broken_message_ends_where_it_breaks() {
        assert_eq!(fields(&[0x08, 0x05, 0x12, 0x7f, 0x01]), [(1, Field::Int(5))]);
        assert!(fields(&[0xff; 12]).is_empty());
        assert!(fields(&[0x0a, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x01]).is_empty());
    }

    #[test]
    fn a_servers_words_are_unescaped() {
        assert_eq!(percent(b"50%25 of %E3%82%A2 %zz %"), "50% of ア %zz %");
    }
}
