use std::collections::BTreeMap;
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, SocketAddrV4, TcpListener, TcpStream};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use crate::engine::{Engine, Request, Response, error_response};
use crate::spec::SimulatorSpec;

pub const DEFAULT_SERVER_ADDR: SocketAddr =
    SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 8080));
pub const MAX_BODY_BYTES: usize = 1024 * 1024;
pub const MAX_SERVER_WORKERS: usize = 32;
const MAX_HEADER_BYTES: usize = 64 * 1024;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);

/// A loopback HTTP/1.x adapter. All simulation state remains in `Engine`.
pub struct Server {
    listener: TcpListener,
    engine: Engine,
}

impl Server {
    pub fn bind(spec: SimulatorSpec, address: SocketAddr) -> io::Result<Self> {
        Ok(Self {
            listener: TcpListener::bind(address)?,
            engine: Engine::new(spec),
        })
    }

    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.listener.local_addr()
    }

    pub fn run(mut self) -> io::Result<()> {
        for connection in self.listener.incoming() {
            let Ok(stream) = connection else {
                continue;
            };
            if handle_connection(stream, &mut self.engine).is_err() {
                continue;
            }
        }
        Ok(())
    }

    pub fn run_with_workers(self, worker_count: usize) -> io::Result<()> {
        if worker_count == 0 || worker_count > MAX_SERVER_WORKERS {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("worker count must be between 1 and {MAX_SERVER_WORKERS}"),
            ));
        }
        let engine = Arc::new(Mutex::new(self.engine));
        let (sender, receiver) = mpsc::sync_channel::<TcpStream>(worker_count * 2);
        let receiver = Arc::new(Mutex::new(receiver));
        let mut workers = Vec::with_capacity(worker_count);
        for _ in 0..worker_count {
            let receiver = Arc::clone(&receiver);
            let engine = Arc::clone(&engine);
            workers.push(thread::Builder::new().spawn(move || {
                loop {
                    let received = match receiver.lock() {
                        Ok(receiver) => receiver.recv(),
                        Err(_) => break,
                    };
                    let Ok(stream) = received else {
                        break;
                    };
                    handle_pooled_connection(stream, &engine);
                }
            })?);
        }
        for connection in self.listener.incoming() {
            match connection {
                Ok(stream) => sender.send(stream).map_err(|_| {
                    io::Error::new(io::ErrorKind::BrokenPipe, "HTTP worker queue closed")
                })?,
                Err(_) => continue,
            }
        }
        drop(sender);
        drop(receiver);
        for worker in workers {
            worker
                .join()
                .map_err(|_| io::Error::other("HTTP worker thread terminated unexpectedly"))?;
        }
        Ok(())
    }
}

fn handle_connection(mut stream: TcpStream, engine: &mut Engine) -> io::Result<()> {
    let deadline = Instant::now() + REQUEST_TIMEOUT;
    stream.set_write_timeout(Some(remaining(deadline)?))?;
    let response = match read_request(&mut stream, deadline)? {
        ReadResult::Closed => return Ok(()),
        ReadResult::Response(response) => response,
        ReadResult::Request(request, headers) => engine.handle_with_headers(request, &headers),
    };
    write_response(&mut stream, response, deadline)
}

fn handle_pooled_connection(mut stream: TcpStream, engine: &Mutex<Engine>) {
    let result = (|| {
        let deadline = Instant::now() + REQUEST_TIMEOUT;
        stream.set_write_timeout(Some(remaining(deadline)?))?;
        let response = match read_request(&mut stream, deadline)? {
            ReadResult::Closed => return Ok(()),
            ReadResult::Response(response) => response,
            ReadResult::Request(request, headers) => engine
                .lock()
                .map_err(|_| io::Error::other("simulator state lock is unavailable"))?
                .handle_with_headers(request, &headers),
        };
        write_response(&mut stream, response, deadline)
    })();
    drop(result);
}

struct HttpRequest {
    request: Request,
    headers: BTreeMap<String, String>,
}

enum ReadResult {
    Closed,
    Response(Response),
    Request(Request, BTreeMap<String, String>),
}

impl ReadResult {
    fn request(request: HttpRequest) -> Self {
        Self::Request(request.request, request.headers)
    }
}

fn read_request(stream: &mut TcpStream, deadline: Instant) -> io::Result<ReadResult> {
    let mut buffer = Vec::new();
    let header_end = loop {
        if let Some(position) = find_bytes(&buffer, b"\r\n\r\n") {
            break position + 4;
        }
        if buffer.len() > MAX_HEADER_BYTES {
            return Ok(bad_request(
                "headers_too_large",
                "HTTP headers exceed the 64 KiB limit",
            ));
        }
        let mut chunk = [0_u8; 2048];
        stream.set_read_timeout(Some(remaining(deadline)?))?;
        let count = stream.read(&mut chunk)?;
        if count == 0 {
            return if buffer.is_empty() {
                Ok(ReadResult::Closed)
            } else {
                Ok(bad_request(
                    "invalid_http",
                    "Incomplete HTTP request headers",
                ))
            };
        }
        buffer.extend_from_slice(&chunk[..count]);
    };
    if header_end > MAX_HEADER_BYTES {
        return Ok(bad_request(
            "headers_too_large",
            "HTTP headers exceed the 64 KiB limit",
        ));
    }

    let head = match std::str::from_utf8(&buffer[..header_end - 4]) {
        Ok(head) => head,
        Err(_) => return Ok(bad_request("invalid_http", "HTTP headers must be UTF-8")),
    };
    let mut lines = head.split("\r\n");
    let request_line = lines.next().unwrap_or_default();
    let parts: Vec<_> = request_line.split(' ').collect();
    if parts.len() != 3
        || parts.iter().any(|part| part.is_empty())
        || !matches!(parts[2], "HTTP/1.0" | "HTTP/1.1")
        || !is_valid_request_target(parts[1])
        || !is_token(parts[0])
    {
        return Ok(bad_request(
            "invalid_http",
            "Expected `METHOD /path HTTP/1.1` or HTTP/1.0",
        ));
    }

    let method = parts[0].to_owned();
    let path = parts[1].to_owned();

    let mut headers = BTreeMap::new();
    let mut content_length = None;
    for line in lines {
        if line.is_empty() || line.contains(['\r', '\n']) {
            return Ok(bad_request("invalid_http", "Malformed HTTP header line"));
        }
        let Some((name, value)) = line.split_once(':') else {
            return Ok(bad_request(
                "invalid_http",
                "HTTP headers require `name: value`",
            ));
        };
        if !is_token(name)
            || value
                .chars()
                .any(|character| character.is_control() && character != '\t')
        {
            return Ok(bad_request(
                "invalid_header",
                "Invalid HTTP header name or value",
            ));
        }
        if headers
            .keys()
            .any(|existing: &String| existing.eq_ignore_ascii_case(name))
        {
            return Ok(bad_request(
                "invalid_header",
                "Duplicate HTTP header names are not supported",
            ));
        }
        let value = value.trim_matches([' ', '\t']).to_owned();
        if name.eq_ignore_ascii_case("content-length") {
            if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
                return Ok(bad_request(
                    "invalid_content_length",
                    "Content-Length must contain only ASCII digits",
                ));
            }
            match value.parse::<usize>() {
                Ok(length) => content_length = Some(length),
                Err(_) => {
                    return Ok(bad_request(
                        "invalid_content_length",
                        "Content-Length must be a nonnegative integer",
                    ));
                }
            }
        }
        if name.eq_ignore_ascii_case("transfer-encoding") {
            return Ok(bad_request(
                "unsupported_transfer_encoding",
                "Transfer-Encoding is not supported; use Content-Length",
            ));
        }
        headers.insert(name.to_owned(), value);
    }

    let content_length = content_length.unwrap_or(0);
    if content_length > MAX_BODY_BYTES {
        return Ok(ReadResult::Response(error_response(
            413,
            "body_too_large",
            "JSON request bodies are limited to 1 MiB",
        )));
    }
    let message_end = header_end + content_length;
    while buffer.len() < message_end {
        let mut chunk = [0_u8; 2048];
        stream.set_read_timeout(Some(remaining(deadline)?))?;
        let count = stream.read(&mut chunk)?;
        if count == 0 {
            return Ok(bad_request(
                "invalid_http",
                "Request body is shorter than Content-Length",
            ));
        }
        buffer.extend_from_slice(&chunk[..count]);
    }
    let body = if content_length == 0 {
        None
    } else {
        match serde_json::from_slice(&buffer[header_end..message_end]) {
            Ok(body) => Some(body),
            Err(_) => {
                return Ok(bad_request(
                    "invalid_json",
                    "Request body must contain one valid JSON value",
                ));
            }
        }
    };
    Ok(ReadResult::request(HttpRequest {
        request: Request { method, path, body },
        headers,
    }))
}

fn bad_request(code: &str, message: &str) -> ReadResult {
    ReadResult::Response(error_response(400, code, message))
}

fn write_response(stream: &mut TcpStream, response: Response, deadline: Instant) -> io::Result<()> {
    stream.set_write_timeout(Some(remaining(deadline)?))?;
    let body = if response.status == 204 {
        Vec::new()
    } else {
        serde_json::to_vec(&response.body).expect("response JSON serialization cannot fail")
    };
    write!(
        stream,
        "HTTP/1.1 {} {}\r\n",
        response.status,
        reason(response.status)
    )?;
    for (name, value) in response.headers {
        write!(stream, "{name}: {value}\r\n")?;
    }
    write!(
        stream,
        "content-length: {}\r\nconnection: close\r\n\r\n",
        body.len()
    )?;
    stream.write_all(&body)?;
    stream.flush()?;
    stream.shutdown(Shutdown::Write)?;
    let mut discard = [0_u8; 2048];
    while let Ok(timeout) = remaining(deadline) {
        stream.set_read_timeout(Some(timeout))?;
        match stream.read(&mut discard) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
    }
    Ok(())
}

fn remaining(deadline: Instant) -> io::Result<Duration> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|duration| !duration.is_zero())
        .ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "HTTP request deadline exceeded"))
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        201 => "Created",
        204 => "No Content",
        400 => "Bad Request",
        404 => "Not Found",
        409 => "Conflict",
        412 => "Precondition Failed",
        413 => "Content Too Large",
        422 => "Unprocessable Content",
        429 => "Too Many Requests",
        _ => "Response",
    }
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn is_valid_request_target(value: &str) -> bool {
    value.starts_with('/')
        && value
            .bytes()
            .all(|byte| (0x21..=0x7e).contains(&byte) && byte != b'#')
}

fn is_token(value: &str) -> bool {
    !value.is_empty()
        && value.bytes().all(|byte| {
            byte.is_ascii_alphanumeric()
                || matches!(
                    byte,
                    b'!' | b'#'
                        | b'$'
                        | b'%'
                        | b'&'
                        | b'\''
                        | b'*'
                        | b'+'
                        | b'-'
                        | b'.'
                        | b'^'
                        | b'_'
                        | b'`'
                        | b'|'
                        | b'~'
                )
        })
}
