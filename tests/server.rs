use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use doppelstate::server::{DEFAULT_SERVER_ADDR, MAX_BODY_BYTES, Server};
use doppelstate::spec::SimulatorSpec;
use serde_json::{Value, json};

const SPEC: &str = include_str!("../fixtures/todo.simulator.json");

#[derive(Debug)]
struct HttpResponse {
    status: u16,
    headers: BTreeMap<String, String>,
    body: Vec<u8>,
}

impl HttpResponse {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap()
    }
}

fn start() -> SocketAddr {
    let spec = SimulatorSpec::from_json_str(SPEC).unwrap();
    let server = Server::bind(spec, "127.0.0.1:0".parse().unwrap()).unwrap();
    let address = server.local_addr().unwrap();
    assert!(address.ip().is_loopback());
    thread::spawn(move || {
        let _ = server.run();
    });
    address
}

fn start_pooled(workers: usize) -> SocketAddr {
    let spec = SimulatorSpec::from_json_str(SPEC).unwrap();
    let server = Server::bind(spec, "127.0.0.1:0".parse().unwrap()).unwrap();
    let address = server.local_addr().unwrap();
    assert!(address.ip().is_loopback());
    thread::spawn(move || {
        let _ = server.run_with_workers(workers);
    });
    address
}

fn send(address: SocketAddr, request: impl AsRef<[u8]>) -> HttpResponse {
    let request = request.as_ref();
    let mut stream = TcpStream::connect(address).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    stream.write_all(request).unwrap();
    stream.shutdown(Shutdown::Write).unwrap();
    let mut bytes = Vec::new();
    let mut chunk = [0_u8; 2048];
    loop {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(count) => bytes.extend_from_slice(&chunk[..count]),
            Err(error)
                if error.kind() == std::io::ErrorKind::ConnectionReset && !bytes.is_empty() =>
            {
                break;
            }
            Err(error) => panic!("response read failed: {error}"),
        }
    }
    let split = bytes
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .unwrap_or_else(|| {
            panic!(
                "no HTTP response headers for request {:?}",
                String::from_utf8_lossy(&request[..request.len().min(120)])
            )
        });
    let head = std::str::from_utf8(&bytes[..split]).unwrap();
    let mut lines = head.split("\r\n");
    let status = lines
        .next()
        .unwrap()
        .split(' ')
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    let headers = lines
        .map(|line| {
            let (name, value) = line.split_once(':').unwrap();
            (name.to_ascii_lowercase(), value.trim().to_owned())
        })
        .collect::<BTreeMap<_, _>>();
    let body = bytes[split + 4..].to_vec();
    assert_eq!(
        headers["content-length"].parse::<usize>().unwrap(),
        body.len()
    );
    assert_eq!(headers["connection"], "close");
    HttpResponse {
        status,
        headers,
        body,
    }
}

fn json_request(method: &str, path: &str, body: &Value, headers: &[(&str, &str)]) -> String {
    let body = serde_json::to_vec(body).unwrap();
    let mut request = format!(
        "{method} {path} HTTP/1.1\r\nhost: localhost\r\ncontent-length: {}\r\n",
        body.len()
    );
    for (name, value) in headers {
        request.push_str(&format!("{name}: {value}\r\n"));
    }
    request.push_str("\r\n");
    format!("{request}{}", String::from_utf8(body).unwrap())
}

#[test]
fn loopback_transport_serves_stateful_crud_queries_and_conditionals() {
    let address = start();
    let initial = send(address, "GET /todos HTTP/1.1\r\nhost: localhost\r\n\r\n");
    assert_eq!(initial.status, 200);
    assert_eq!(initial.json().as_array().unwrap().len(), 1);

    let created = send(
        address,
        json_request(
            "POST",
            "/todos",
            &json!({"id": "todo-2", "title": "HTTP", "completed": false, "metadata": {"a": 1, "b": 2}}),
            &[],
        ),
    );
    assert_eq!(created.status, 201);
    let etag = created.headers["etag"].clone();

    let stale = send(
        address,
        json_request(
            "PATCH",
            "/todos/todo-2",
            &json!({"completed": true}),
            &[("If-Match", "\"stale\"")],
        ),
    );
    assert_eq!(stale.status, 412);
    assert_eq!(stale.json()["error"]["code"], "precondition_failed");

    let updated = send(
        address,
        json_request(
            "PATCH",
            "/todos/todo-2",
            &json!({"completed": true, "metadata": {"a": null, "c": 3}}),
            &[("if-match", &etag)],
        ),
    );
    assert_eq!(updated.status, 200);
    assert_eq!(updated.json()["metadata"], json!({"a": null, "c": 3}));
    let etag = updated.headers["etag"].clone();

    let filtered = send(
        address,
        "GET /todos?completed=true&sort=title HTTP/1.1\r\nhost: localhost\r\n\r\n",
    );
    assert_eq!(filtered.status, 200);
    assert_eq!(filtered.json().as_array().unwrap().len(), 1);
    assert_eq!(filtered.json()[0]["id"], "todo-2");

    let deleted = send(
        address,
        format!("DELETE /todos/todo-2 HTTP/1.1\r\nhost: localhost\r\nif-match: {etag}\r\n\r\n"),
    );
    assert_eq!(deleted.status, 204);
    assert!(deleted.body.is_empty());
    let missing = send(
        address,
        "GET /todos/todo-2 HTTP/1.1\r\nhost: localhost\r\n\r\n",
    );
    assert_eq!(missing.status, 404);
    let initial = send(
        address,
        "GET /todos/todo-1 HTTP/1.1\r\nhost: localhost\r\n\r\n",
    );
    assert_eq!(initial.status, 200);
}

#[test]
fn idle_connection_does_not_stop_later_requests() {
    let address = start();
    let idle = TcpStream::connect(address).unwrap();
    idle.set_read_timeout(Some(Duration::from_secs(1))).unwrap();

    let valid = send(
        address,
        "GET /todos/todo-1 HTTP/1.1\r\nhost: localhost\r\n\r\n",
    );
    assert_eq!(valid.status, 200);
    drop(idle);
}

#[test]
fn malformed_transport_requests_do_not_stop_later_connections() {
    let address = start();
    let invalid_json = send(
        address,
        "POST /todos HTTP/1.1\r\nhost: localhost\r\ncontent-length: 1\r\n\r\n{",
    );
    assert_eq!(invalid_json.status, 400);
    assert_eq!(invalid_json.json()["error"]["code"], "invalid_json");

    let duplicate = send(
        address,
        "GET /todos/todo-1 HTTP/1.1\r\nhost: localhost\r\nIf-Match: *\r\nif-match: *\r\n\r\n",
    );
    assert_eq!(duplicate.status, 400);
    assert_eq!(duplicate.json()["error"]["code"], "invalid_header");

    for value in ["nope", "+1", "1.0", "１"] {
        let length = send(
            address,
            format!("POST /todos HTTP/1.1\r\nhost: localhost\r\ncontent-length: {value}\r\n\r\n"),
        );
        assert_eq!(length.status, 400);
        assert_eq!(length.json()["error"]["code"], "invalid_content_length");
    }

    let chunked = send(
        address,
        "POST /todos HTTP/1.1\r\nhost: localhost\r\ntransfer-encoding: chunked\r\n\r\n",
    );
    assert_eq!(chunked.status, 400);
    assert_eq!(
        chunked.json()["error"]["code"],
        "unsupported_transfer_encoding"
    );

    let query = send(
        address,
        "GET /todos?sort HTTP/1.1\r\nhost: localhost\r\n\r\n",
    );
    assert_eq!(query.status, 400);
    assert_eq!(query.json()["error"]["code"], "invalid_query");

    for target in [
        "/todos/todo-1#fragment",
        "/todos/\ttodo-1",
        "/todos/todo-\u{7f}",
        "/todos/é",
    ] {
        let invalid_target = send(
            address,
            format!("GET {target} HTTP/1.1\r\nhost: localhost\r\n\r\n"),
        );
        assert_eq!(invalid_target.status, 400);
        assert_eq!(invalid_target.json()["error"]["code"], "invalid_http");
    }

    let valid = send(
        address,
        "GET /todos/todo-1 HTTP/1.1\r\nhost: localhost\r\n\r\n",
    );
    assert_eq!(valid.status, 200);
}

#[test]
fn transport_enforces_header_body_and_incomplete_request_limits() {
    let address = start();
    let too_large = send(
        address,
        format!(
            "POST /todos HTTP/1.1\r\nhost: localhost\r\ncontent-length: {}\r\n\r\n",
            MAX_BODY_BYTES + 1
        ),
    );
    assert_eq!(too_large.status, 413);
    assert_eq!(too_large.json()["error"]["code"], "body_too_large");

    let huge_header = format!(
        "GET /todos HTTP/1.1\r\nhost: localhost\r\nx-large: {}\r\n\r\n",
        "a".repeat(70 * 1024)
    );
    let headers = send(address, huge_header);
    assert_eq!(headers.status, 400);
    assert_eq!(headers.json()["error"]["code"], "headers_too_large");

    let incomplete = send(
        address,
        "POST /todos HTTP/1.1\r\nhost: localhost\r\ncontent-length: 5\r\n\r\n{",
    );
    assert_eq!(incomplete.status, 400);
    assert_eq!(incomplete.json()["error"]["code"], "invalid_http");

    let valid = send(
        address,
        "GET /todos/todo-1 HTTP/1.1\r\nhost: localhost\r\n\r\n",
    );
    assert_eq!(valid.status, 200);
}

#[test]
fn slow_partial_client_does_not_prevent_eventual_later_success() {
    let address = start();
    let mut slow = TcpStream::connect(address).unwrap();
    slow.write_all(b"GET /todos HTTP/1.1\r\nhost: localhost\r\nx-slow: partial")
        .unwrap();
    thread::sleep(Duration::from_millis(100));

    let waiting = send(
        address,
        "GET /todos/todo-1 HTTP/1.1\r\nhost: localhost\r\n\r\n",
    );
    assert_eq!(waiting.status, 200);
    drop(slow);

    let recovered = send(
        address,
        "GET /todos/todo-1 HTTP/1.1\r\nhost: localhost\r\n\r\n",
    );
    assert_eq!(recovered.status, 200);
}

#[test]
fn transport_accepts_exactly_one_mebibyte_json_body_and_recovers() {
    let address = start();
    let empty = serde_json::to_vec(&json!({"title": ""})).unwrap();
    let padding = MAX_BODY_BYTES - empty.len();
    let body = serde_json::to_vec(&json!({"title": "a".repeat(padding)})).unwrap();
    assert_eq!(body.len(), MAX_BODY_BYTES);
    let mut request = format!(
        "PATCH /todos/todo-1 HTTP/1.1\r\nhost: localhost\r\ncontent-length: {}\r\n\r\n",
        body.len()
    )
    .into_bytes();
    request.extend_from_slice(&body);

    let large = send(address, request);
    assert_eq!(large.status, 200);
    assert_eq!(large.json()["title"].as_str().unwrap().len(), padding);

    let restored = send(
        address,
        json_request(
            "PATCH",
            "/todos/todo-1",
            &json!({"title": "small again"}),
            &[],
        ),
    );
    assert_eq!(restored.status, 200);
    assert_eq!(restored.json()["title"], "small again");
}

#[test]
fn serve_cli_binds_loopback_and_exposes_the_real_port() {
    assert_eq!(DEFAULT_SERVER_ADDR.to_string(), "127.0.0.1:8080");
    for workers in [None, Some(2)] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_doppelstate"));
        command
            .arg("serve")
            .arg("--spec")
            .arg(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/fixtures/todo.simulator.json"
            ))
            .arg("--port")
            .arg("0")
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        if let Some(workers) = workers {
            command.arg("--workers").arg(workers.to_string());
        }
        let mut child = command.spawn().unwrap();
        let mut line = String::new();
        BufReader::new(child.stderr.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        assert!(
            line.starts_with("doppelstate: listening on http://127.0.0.1:"),
            "{line}"
        );
        let address = line
            .trim()
            .rsplit("http://")
            .next()
            .unwrap()
            .parse()
            .unwrap();
        let response = send(
            address,
            "GET /todos/todo-1 HTTP/1.1\r\nhost: localhost\r\n\r\n",
        );
        assert_eq!(response.status, 200);
        child.kill().unwrap();
        child.wait().unwrap();
    }
}

#[test]
fn serve_cli_rejects_out_of_bounds_worker_counts_before_binding() {
    for workers in ["0", "33", "invalid"] {
        let output = Command::new(env!("CARGO_BIN_EXE_doppelstate"))
            .args([
                "serve",
                "--spec",
                concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/todo.simulator.json"),
                "--port",
                "0",
                "--workers",
                workers,
            ])
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2), "{output:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("workers must be an integer from 1 to 32"));
        assert!(!stderr.contains("listening"));
    }
}

#[test]
fn worker_pool_allows_progress_while_another_client_is_slow() {
    let address = start_pooled(2);
    let mut slow = TcpStream::connect(address).unwrap();
    slow.write_all(b"GET /todos HTTP/1.1\r\nhost: localhost\r\nx-slow: partial")
        .unwrap();
    thread::sleep(Duration::from_millis(100));
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let response = send(
            address,
            "GET /todos/todo-1 HTTP/1.1\r\nhost: localhost\r\n\r\n",
        );
        sender.send(response).unwrap();
    });
    let response = receiver
        .recv_timeout(Duration::from_secs(1))
        .expect("pooled request must not wait for the slow client");
    assert_eq!(response.status, 200);
    drop(slow);
}

#[test]
fn worker_pool_preserves_state_and_validates_worker_bounds() {
    let address = start_pooled(3);
    let created = send(
        address,
        json_request(
            "POST",
            "/todos",
            &json!({"id":"todo-pool","title":"pooled","completed":false}),
            &[],
        ),
    );
    assert_eq!(created.status, 201);
    let fetched = send(
        address,
        "GET /todos/todo-pool HTTP/1.1\r\nhost: localhost\r\n\r\n",
    );
    assert_eq!(fetched.status, 200);
    assert_eq!(fetched.json()["title"], "pooled");

    for workers in [0, doppelstate::server::MAX_SERVER_WORKERS + 1] {
        let spec = SimulatorSpec::from_json_str(SPEC).unwrap();
        let server = Server::bind(spec, "127.0.0.1:0".parse().unwrap()).unwrap();
        let error = server.run_with_workers(workers).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
    }
}
