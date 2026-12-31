//! HTTP/1.1 for a page on this computer: one request for each connection, with limits.
//! What the page does not need is refused.
use std::borrow::Cow;
use std::hint::black_box;
use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use sprout::secret::Secret;

/// The cookies of other programs on this computer come along.
const LONGEST_HEAD: usize = 32 << 10;
/// An image of 4 MB in Base64
const LONGEST_BODY: usize = 6 << 20;
const PATIENCE: Duration = Duration::from_secs(10);
const CONNECTIONS: usize = 32;
/// The header with the secret of this start
const KEY: &str = "x-sprout-key";

const POLICY: &str = "default-src 'none'; script-src 'self'; style-src 'self'; \
                      img-src 'self'; font-src 'self'; connect-src 'self'; base-uri 'none'; \
                      form-action 'none'; frame-ancestors 'none'; \
                      require-trusted-types-for 'script'";

pub struct Request {
    pub path: String,
    /// `None` for GET
    pub body: Option<Secret>,
}

pub struct Response {
    pub status: u16,
    pub kind: &'static str,
    pub body: Cow<'static, [u8]>,
}

/// Who may ask, and for what.
pub struct Guard {
    /// `127.0.0.1` and the port
    pub host: String,
    pub key: String,
}

struct Head {
    method: String,
    path: String,
    headers: Vec<(String, String)>,
}

impl Head {
    fn parse(text: &[u8]) -> Option<Self> {
        let text = std::str::from_utf8(text).ok()?;
        let mut lines = text.split("\r\n");
        let mut first = lines.next()?.split(' ');
        let (method, path) = (first.next()?.to_owned(), first.next()?.to_owned());
        if first.next()? != "HTTP/1.1" || first.next().is_some() {
            return None;
        }
        let mut headers: Vec<(String, String)> = Vec::new();
        for line in lines {
            let (name, value) = line.split_once(':')?;
            let valid = |b: u8| b.is_ascii_alphanumeric() || b == b'-' || b == b'_';
            let name = name.to_ascii_lowercase();
            let known = headers.iter().any(|(n, _)| *n == name);
            let odd = name.is_empty() || !name.bytes().all(valid) || line.contains(['\r', '\n']);
            if known || odd {
                return None;
            }
            headers.push((name, value.trim().to_owned()));
        }
        Some(Self {
            method,
            path,
            headers,
        })
    }

    fn get(&self, name: &str) -> Option<&str> {
        let found = self.headers.iter().find(|(n, _)| n == name);
        found.map(|(_, value)| &value[..])
    }
}

impl Guard {
    /// The length of the body that may follow, if the method has one.
    fn check(&self, head: &Head) -> Result<Option<usize>, u16> {
        // Another name for this address would be DNS rebinding.
        if head.get("host") != Some(&self.host) {
            return Err(403);
        }
        let post = head.method == "POST";
        let origin = head.get("origin").map(|o| o.strip_prefix("http://"));
        if origin.is_some_and(|o| o != Some(&self.host)) || post && origin.is_none() {
            return Err(403);
        }
        let api = head.path.starts_with("/api/");
        if api && !head.get(KEY).is_some_and(|k| same(k, &self.key)) {
            return Err(403);
        }
        if head.get("transfer-encoding").is_some() {
            return Err(400);
        }
        match &head.method[..] {
            "GET" => match head.get("content-length") {
                None | Some("0") => Ok(None),
                Some(_) => Err(400),
            },
            "POST" if api => {
                if head.get("content-type") != Some("application/json") {
                    return Err(415);
                }
                let length = head.get("content-length").ok_or(411u16)?;
                let digits = length.bytes().all(|b| b.is_ascii_digit());
                match length.parse() {
                    Ok(n) if digits && n <= LONGEST_BODY => Ok(Some(n)),
                    _ if digits && !length.is_empty() => Err(413),
                    _ => Err(400),
                }
            }
            _ => Err(405),
        }
    }
}

/// Takes the same time wherever two texts of one length differ.
fn same(a: &str, b: &str) -> bool {
    let different = a.bytes().zip(b.bytes()).fold(0, |d, (a, b)| d | (a ^ b));
    a.len() == b.len() && black_box(different) == 0
}

/// Answers until the program ends.
pub fn serve(
    listener: &TcpListener,
    guard: Guard,
    answer: impl Fn(Request) -> Response + Send + Sync + 'static,
) {
    let shared = Arc::new((guard, answer));
    for connection in listener.incoming() {
        // One reference for each connection and this one
        let full = Arc::strong_count(&shared) > CONNECTIONS;
        let (Ok(mut connection), false) = (connection, full) else {
            continue;
        };
        let shared = shared.clone();
        thread::spawn(move || {
            let (guard, answer) = &*shared;
            let result = receive(&mut connection, guard);
            let refused = result.is_err();
            let response = result.map_or_else(refusal, answer);
            let _ = send(&mut connection, &response);
            if refused {
                // Closing a connection with unread data would discard the answer.
                let _ = connection.shutdown(Shutdown::Write);
                let _ = connection.set_read_timeout(Some(Duration::from_millis(200)));
                let _ = io::copy(&mut connection.take(1 << 16), &mut io::sink());
            }
        });
    }
}

fn receive(connection: &mut TcpStream, guard: &Guard) -> Result<Request, u16> {
    let end = Instant::now() + PATIENCE;
    let mut read = |into: &mut [u8]| {
        let left = end.saturating_duration_since(Instant::now());
        // No time left is an error of the first call.
        let result = connection.set_read_timeout(Some(left));
        match result.and_then(|()| connection.read(into)) {
            Ok(0) => Err(400u16),
            Ok(n) => Ok(n),
            Err(_) => Err(408),
        }
    };
    // The start of a body can follow in the same piece.
    let mut buffer = Secret::new(vec![0; LONGEST_HEAD]);
    let (mut filled, end_of_head) = (0, b"\r\n\r\n");
    let head = loop {
        filled += read(&mut buffer.bytes_mut()[filled..])?;
        let seen = &buffer.bytes()[..filled];
        if let Some(at) = seen.windows(4).position(|w| w == end_of_head) {
            break at;
        }
        if filled == LONGEST_HEAD {
            return Err(431);
        }
    };
    let rest = &buffer.bytes()[head + end_of_head.len()..filled];
    let head = Head::parse(&buffer.bytes()[..head]).ok_or(400u16)?;
    let body = match guard.check(&head)? {
        None if rest.is_empty() => None,
        Some(length) if rest.len() <= length => {
            let mut body = Secret::new(vec![0; length]);
            body.bytes_mut()[..rest.len()].copy_from_slice(rest);
            let mut filled = rest.len();
            while filled < length {
                filled += read(&mut body.bytes_mut()[filled..])?;
            }
            Some(body)
        }
        _ => return Err(400),
    };
    Ok(Request {
        path: head.path,
        body,
    })
}

pub fn refusal(status: u16) -> Response {
    Response {
        status,
        kind: "text/plain",
        body: reason(status).as_bytes().into(),
    }
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        411 => "Length Required",
        413 => "Content Too Large",
        415 => "Unsupported Media Type",
        431 => "Request Header Fields Too Large",
        _ => "Bad Request",
    }
}

fn send(connection: &mut TcpStream, r: &Response) -> io::Result<()> {
    connection.set_write_timeout(Some(PATIENCE))?;
    let head = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\
         Cache-Control: no-store\r\nContent-Security-Policy: {POLICY}\r\n\
         Cross-Origin-Opener-Policy: same-origin\r\nCross-Origin-Resource-Policy: same-origin\r\n\
         Referrer-Policy: no-referrer\r\nX-Content-Type-Options: nosniff\r\n\r\n",
        r.status,
        reason(r.status),
        r.kind,
        r.body.len()
    );
    connection.write_all(&[head.as_bytes(), &r.body].concat())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_key_has_to_match() {
        assert!(same("0a1b", "0a1b"));
        for wrong in ["", "0a1", "0a1c", "0a1b0"] {
            assert!(!same(wrong, "0a1b"));
        }
    }

    #[test]
    fn a_head_has_one_form() {
        let parse = |text: &str| Head::parse(text.as_bytes());
        let head = parse("GET / HTTP/1.1\r\nHost: a\r\nX-B:\t b ").unwrap();
        assert_eq!((head.get("host"), head.get("x-b")), (Some("a"), Some("b")));
        for bad in [
            "",
            "GET /",
            "GET / HTTP/1.0",
            "GET  / HTTP/1.1",
            "GET / HTTP/1.1 ",
            "GET / HTTP/1.1\r\nHost",
            "GET / HTTP/1.1\r\nHost : a",
            "GET / HTTP/1.1\r\nHost: a\r\n b",
            "GET / HTTP/1.1\r\nHost: a\r\nhost: a",
            "GET / HTTP/1.1\r\nHost: a\nX: b",
        ] {
            assert!(parse(bad).is_none(), "{bad:?}");
        }
    }
}
