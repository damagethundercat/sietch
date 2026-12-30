//! Minimal HTTP/1.1 client for the loopback bridge: no TLS, proxies or redirects.
use std::{
    io::{self, BufRead, BufReader, Error, ErrorKind, Read, Write},
    net::{SocketAddr, TcpStream, ToSocketAddrs},
    time::{Duration, Instant},
};

const MAX_LINE: u64 = 64 * 1024;
/// Keeps a runaway endpoint from exhausting memory.
const MAX_BODY: u64 = 32 * 1024 * 1024;

pub struct Request<'a> {
    pub base: &'a str,
    pub route: &'a str,
    pub token: &'a str,
    pub slot: Option<&'a str>,
    pub body: Option<Vec<u8>>,
    pub timeout: Duration,
}
#[derive(Debug)]
pub struct Response {
    pub code: u16,
    pub reason: String,
    pub body: Vec<u8>,
}

fn invalid(message: &str) -> Error {
    Error::new(ErrorKind::InvalidData, message)
}

fn too_large(max: u64) -> Error {
    invalid(&format!("Bridge response exceeds the {max} byte limit"))
}

/// Splits `http://<loopback>[:port][/prefix]` into authority, port and prefix.
fn endpoint(base: &str) -> io::Result<(&str, &str, u16, &str)> {
    let bad = || {
        Error::new(
            ErrorKind::InvalidInput,
            "Expected a loopback http:// SIETCH_API_URL",
        )
    };
    let rest = base.strip_prefix("http://").ok_or_else(bad)?;
    let (authority, prefix) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    let split = if authority.starts_with('[') {
        authority.find(']').ok_or_else(bad)? + 1
    } else {
        authority.find(':').unwrap_or(authority.len())
    };
    let (host, port) = authority.split_at(split);
    if !matches!(host, "127.0.0.1" | "localhost" | "[::1]") {
        return Err(bad());
    }
    let port = match port.strip_prefix(':') {
        Some(p) => p.parse().map_err(|_| bad())?,
        None if port.is_empty() => 80,
        None => return Err(bad()),
    };
    let prefix = prefix.trim_end_matches('/');
    if !prefix.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(bad());
    }
    Ok((authority, host.trim_matches(['[', ']']), port, prefix))
}

/// Applies one deadline to the whole exchange rather than to each socket call.
struct Timed {
    stream: TcpStream,
    deadline: Instant,
}
fn remaining(deadline: Instant) -> io::Result<Duration> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|d| !d.is_zero())
        .ok_or_else(|| Error::new(ErrorKind::TimedOut, "Bridge request timed out"))
}
fn timed_out(e: Error) -> Error {
    if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) {
        Error::new(ErrorKind::TimedOut, "Bridge request timed out")
    } else {
        e
    }
}
impl Read for Timed {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.stream
            .set_read_timeout(Some(remaining(self.deadline)?))?;
        self.stream.read(buf).map_err(timed_out)
    }
}
impl Write for Timed {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.stream
            .set_write_timeout(Some(remaining(self.deadline)?))?;
        self.stream.write(buf).map_err(timed_out)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.stream.flush()
    }
}

pub fn send(req: &Request) -> io::Result<Response> {
    let (authority, host, port, prefix) = endpoint(req.base)?;
    for (name, value) in [("token", Some(req.token)), ("session slot", req.slot)] {
        // Also blocks header injection.
        if value.is_some_and(|v| !v.bytes().all(|b| b.is_ascii_graphic())) {
            let message = format!("Invalid bridge {name}");
            return Err(Error::new(ErrorKind::InvalidInput, message));
        }
    }
    let deadline = Instant::now() + req.timeout;
    let mut stream = Err(Error::new(ErrorKind::NotFound, "No loopback address"));
    for addr in (host, port)
        .to_socket_addrs()?
        .filter(|a: &SocketAddr| a.ip().is_loopback())
    {
        stream = TcpStream::connect_timeout(&addr, remaining(deadline)?);
        if stream.is_ok() {
            break;
        }
    }
    let stream = stream?;
    let _ = stream.set_nodelay(true);
    let mut stream = Timed { stream, deadline };

    let method = if req.body.is_some() { "POST" } else { "GET" };
    let mut message = format!(
        "{method} {prefix}{} HTTP/1.1\r\nHost: {authority}\r\nAuthorization: Bearer {}\r\n\
         Accept: application/json\r\nConnection: close\r\n",
        req.route, req.token
    );
    if let Some(slot) = req.slot {
        message += &format!("X-Sietch-Slot: {slot}\r\n");
    }
    if let Some(body) = &req.body {
        message += &format!(
            "Content-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\n",
            body.len()
        );
    }
    let mut message = (message + "\r\n").into_bytes();
    message.extend(req.body.iter().flatten());
    let sent = stream.write_all(&message);
    // A server may answer and close before reading the whole body.
    match (read_response(&mut BufReader::new(stream), MAX_BODY), sent) {
        (Err(_), Err(e)) => Err(e),
        (result, _) => result,
    }
}

fn line(r: &mut impl BufRead) -> io::Result<String> {
    let mut buf = vec![];
    r.take(MAX_LINE).read_until(b'\n', &mut buf)?;
    if buf.pop() != Some(b'\n') {
        return Err(invalid("Truncated bridge response"));
    }
    if buf.last() == Some(&b'\r') {
        buf.pop();
    }
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

fn exact(r: &mut impl BufRead, len: u64, body: &mut Vec<u8>, max: u64) -> io::Result<()> {
    if len > max.saturating_sub(body.len() as u64) {
        return Err(too_large(max));
    }
    if r.take(len).read_to_end(body)? as u64 != len {
        return Err(invalid("Truncated bridge response"));
    }
    Ok(())
}

fn read_response(r: &mut impl BufRead, max: u64) -> io::Result<Response> {
    loop {
        let status = line(r)?;
        let mut parts = status.splitn(3, ' ');
        let code = parts
            .next()
            .filter(|v| v.starts_with("HTTP/1."))
            .and_then(|_| parts.next()?.parse::<u16>().ok())
            .ok_or_else(|| invalid("Invalid bridge response"))?;
        let reason = parts.next().unwrap_or("").trim().to_owned();
        let (mut length, mut chunked) = (None, false);
        loop {
            let header = line(r)?;
            if header.is_empty() {
                break;
            }
            let Some((name, value)) = header.split_once(':') else {
                continue;
            };
            if name.eq_ignore_ascii_case("content-length") {
                let n = value.trim().parse::<u64>();
                length = Some(n.map_err(|_| invalid("Invalid Content-Length"))?);
            } else if name.eq_ignore_ascii_case("transfer-encoding") {
                chunked = value
                    .rsplit(',')
                    .next()
                    .is_some_and(|v| v.trim().eq_ignore_ascii_case("chunked"));
            }
        }
        if (100..200).contains(&code) {
            continue;
        }
        let mut body = vec![];
        if matches!(code, 204 | 304) {
        } else if chunked {
            loop {
                let size = line(r)?;
                let size = size.split(';').next().unwrap_or("").trim();
                let size =
                    u64::from_str_radix(size, 16).map_err(|_| invalid("Invalid chunk size"))?;
                if size == 0 {
                    // Discard trailers.
                    while !line(r)?.is_empty() {}
                    break;
                }
                exact(r, size, &mut body, max)?;
                if !line(r)?.is_empty() {
                    return Err(invalid("Invalid chunk"));
                }
            }
        } else if let Some(len) = length {
            exact(r, len, &mut body, max)?;
        } else {
            r.take(max + 1).read_to_end(&mut body)?;
            if body.len() as u64 > max {
                return Err(too_large(max));
            }
        }
        return Ok(Response { code, reason, body });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(raw: &str) -> io::Result<Response> {
        read_response(&mut raw.as_bytes(), MAX_BODY)
    }

    #[test]
    fn body_framing() {
        for raw in [
            "HTTP/1.1 200 OK\r\ncontent-length: 5\r\n\r\nhelloEXTRA",
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: Chunked\r\nContent-Length: 1\r\n\r\n2;ext=1\r\nhe\r\n3\r\nllo\r\n0\r\nX-Trailer: 1\r\n\r\n",
            "HTTP/1.1 200 OK\r\n\r\nhello",
            "HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello",
        ] {
            let res = read(raw).unwrap();
            assert_eq!((res.code, &*res.reason), (200, "OK"));
            assert_eq!(res.body, b"hello");
        }
        let res = read("HTTP/1.1 204\r\n\r\n").unwrap();
        assert_eq!((res.code, res.body.len()), (204, 0));
    }

    #[test]
    fn body_limit() {
        for raw in [
            "HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello",
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nhe\r\n3\r\nllo\r\n0\r\n\r\n",
            "HTTP/1.1 200 OK\r\n\r\nhello",
        ] {
            let res = read_response(&mut raw.as_bytes(), 5).unwrap();
            assert_eq!(res.body, b"hello");
            let error = read_response(&mut raw.as_bytes(), 4).unwrap_err();
            assert!(error.to_string().contains("limit"), "{error}");
        }
        // Rejected from the declared size alone, before any body arrives.
        let error = read("HTTP/1.1 200 OK\r\nContent-Length: 33554433\r\n\r\n").unwrap_err();
        assert!(error.to_string().contains("33554432"), "{error}");
    }

    #[test]
    fn malformed_responses() {
        for raw in [
            "",
            "SSH-2.0\r\n\r\n",
            "HTTP/1.1 200 OK\r\n",
            "HTTP/1.1 200 OK\r\nContent-Length: x\r\n\r\n",
            "HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\nshort",
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\n",
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhel",
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nhello\r\n0\r\n\r\n",
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nhe\r\n",
        ] {
            assert!(read(raw).is_err(), "{raw:?}");
        }
    }

    #[test]
    fn loopback_only() {
        for (base, host, port, prefix) in [
            ("http://127.0.0.1:80", "127.0.0.1", 80, ""),
            ("http://localhost:4000/", "localhost", 4000, ""),
            ("http://[::1]:4000/a/", "::1", 4000, "/a"),
            ("http://localhost", "localhost", 80, ""),
        ] {
            let (_, h, p, x) = endpoint(base).unwrap();
            assert_eq!((h, p, x), (host, port, prefix));
        }
        for base in [
            "",
            "127.0.0.1:80",
            "https://127.0.0.1",
            "http://example.org",
            "http://127.0.0.1.example.org",
            "http://127.0.0.1@example.org",
            "http://127.0.0.1:x",
            "http://[::1",
            "http://[::1]x",
            "http://localhost/a\r\nb",
        ] {
            assert!(endpoint(base).is_err(), "{base:?}");
        }
    }
}
