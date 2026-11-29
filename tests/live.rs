//! End-to-end tests against a throwaway HTTP server on loopback.
//!
//! Deliberately not pointed at a public echo service: nothing in the test
//! suite should leave the machine, and a local server makes timing and status
//! assertions deterministic.

use httpview::client;
use httpview::request::{Method, Pair, Request};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::Duration;

/// What the server saw, so tests can assert on what was actually sent.
#[derive(Debug, Clone)]
struct Seen {
    method: String,
    target: String,
    headers: Vec<(String, String)>,
    body: String,
}

impl Seen {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

/// A single-request server. Returns its base URL and a handle to what it saw.
///
/// Content-Length is computed rather than written by hand: getting it wrong
/// truncates the body and the failure then looks like a client bug.
fn serve(
    status: &'static str,
    content_type: &'static str,
    body: &'static str,
    delay: Duration,
) -> (String, std::thread::JoinHandle<Seen>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let port = listener.local_addr().expect("addr").port();
    let handle = std::thread::spawn(move || {
        let (stream, _) = listener.accept().expect("accept");
        let seen = read_request(&stream);
        if !delay.is_zero() {
            std::thread::sleep(delay);
        }
        let response = format!(
            "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nX-Demo: yes\r\n\r\n{body}",
            body.len()
        );
        let mut stream = stream;
        let _ = stream.write_all(response.as_bytes());
        let _ = stream.flush();
        seen
    });
    (format!("http://127.0.0.1:{port}"), handle)
}

fn read_request(stream: &TcpStream) -> Seen {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line).expect("request line");
    let mut parts = line.split_whitespace();
    let method = parts.next().unwrap_or_default().to_string();
    let target = parts.next().unwrap_or_default().to_string();

    let mut headers = Vec::new();
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header).unwrap_or(0) == 0 {
            break;
        }
        let header = header.trim_end();
        if header.is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':') {
            headers.push((name.trim().to_string(), value.trim().to_string()));
        }
    }

    let length: usize = headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, v)| v.parse().ok())
        .unwrap_or(0);
    let mut body = vec![0u8; length];
    if length > 0 {
        reader.read_exact(&mut body).expect("body");
    }

    Seen {
        method,
        target,
        headers,
        body: String::from_utf8_lossy(&body).into_owned(),
    }
}

/// Deliberately not in alphabetical order, to catch key reordering.
const JSON_BODY: &str = "{\"zebra\":1,\"alpha\":2,\"nested\":{\"a\":[1,2]}}";

fn json_server(delay: Duration) -> (String, std::thread::JoinHandle<Seen>) {
    serve("200 OK", "application/json", JSON_BODY, delay)
}

fn get(url: &str) -> Request {
    Request {
        method: Method::Get,
        url: url.to_string(),
        ..Request::default()
    }
}

#[test]
fn a_get_round_trips_with_status_timing_and_headers() {
    let (base, server) = json_server(Duration::ZERO);
    let response = client::send(&get(&format!("{base}/v1/things")), Duration::from_secs(5))
        .expect("request must succeed");

    assert_eq!(response.status, 200);
    assert_eq!(response.status_text, "OK");
    assert_eq!(response.header("x-demo"), Some("yes"));
    assert!(
        response.duration > Duration::ZERO,
        "a duration was measured"
    );
    assert_eq!(response.bytes, JSON_BODY.len());
    assert!(response.is_json());

    let seen = server.join().expect("server thread");
    assert_eq!(seen.method, "GET");
    assert_eq!(seen.target, "/v1/things");
    assert!(
        seen.header("user-agent")
            .unwrap_or("")
            .starts_with("httpview/"),
        "identifies itself: {:?}",
        seen.header("user-agent")
    );
}

#[test]
fn the_server_key_order_survives_pretty_printing() {
    let (base, server) = json_server(Duration::ZERO);
    let response = client::send(&get(&base), Duration::from_secs(5)).expect("succeed");
    server.join().ok();

    let pretty = response.display_body();
    let zebra = pretty.find("zebra").expect("zebra");
    let alpha = pretty.find("alpha").expect("alpha");
    assert!(zebra < alpha, "alphabetical sorting crept in:\n{pretty}");
    assert!(
        pretty.contains("\n  \"zebra\""),
        "it is indented:\n{pretty}"
    );
}

#[test]
fn query_parameters_arrive_encoded() {
    let (base, server) = json_server(Duration::ZERO);
    let mut request = get(&format!("{base}/search"));
    request.query.push(Pair::new("q", "hello world"));
    request.query.push(Pair::new("filter", "a&b"));
    client::send(&request, Duration::from_secs(5)).expect("succeed");

    let seen = server.join().expect("server thread");
    assert_eq!(seen.target, "/search?q=hello+world&filter=a%26b");
}

#[test]
fn a_post_sends_the_json_body_and_defaults_the_content_type() {
    let (base, server) = json_server(Duration::ZERO);
    let request = Request {
        method: Method::Post,
        url: format!("{base}/users"),
        body: "{\"name\": \"ada\"}".to_string(),
        ..Request::default()
    };
    client::send(&request, Duration::from_secs(5)).expect("succeed");

    let seen = server.join().expect("server thread");
    assert_eq!(seen.method, "POST");
    assert_eq!(seen.body, "{\"name\": \"ada\"}");
    assert_eq!(seen.header("content-type"), Some("application/json"));
}

#[test]
fn an_explicit_content_type_is_not_overridden() {
    let (base, server) = json_server(Duration::ZERO);
    let mut request = Request {
        method: Method::Post,
        url: format!("{base}/x"),
        body: "a=1".to_string(),
        ..Request::default()
    };
    request.headers.push(Pair::new(
        "Content-Type",
        "application/x-www-form-urlencoded",
    ));
    client::send(&request, Duration::from_secs(5)).expect("succeed");

    let seen = server.join().expect("server thread");
    assert_eq!(
        seen.header("content-type"),
        Some("application/x-www-form-urlencoded")
    );
}

#[test]
fn a_get_sends_no_body_even_if_one_was_typed() {
    let (base, server) = json_server(Duration::ZERO);
    let request = Request {
        method: Method::Get,
        url: format!("{base}/x"),
        body: "{\"ignored\": true}".to_string(),
        ..Request::default()
    };
    client::send(&request, Duration::from_secs(5)).expect("succeed");

    let seen = server.join().expect("server thread");
    assert_eq!(seen.body, "", "a GET body would confuse servers");
}

#[test]
fn a_header_placeholder_is_expanded_from_the_environment() {
    // A unique name, since tests share the process environment.
    std::env::set_var("HTTPVIEW_TEST_TOKEN_A", "s3cret");
    let (base, server) = json_server(Duration::ZERO);
    let mut request = get(&format!("{base}/private"));
    request
        .headers
        .push(Pair::new("Authorization", "Bearer $HTTPVIEW_TEST_TOKEN_A"));
    client::send(&request, Duration::from_secs(5)).expect("succeed");

    let seen = server.join().expect("server thread");
    assert_eq!(seen.header("authorization"), Some("Bearer s3cret"));
}

#[test]
fn an_unset_variable_is_refused_before_anything_is_sent() {
    let error = client::send(
        &get("http://127.0.0.1:1/x?token=$HTTPVIEW_TEST_UNSET_XYZ"),
        Duration::from_millis(500),
    )
    .expect_err("must refuse");
    assert!(
        error.contains("HTTPVIEW_TEST_UNSET_XYZ"),
        "names the variable: {error}"
    );
}

#[test]
fn an_error_status_is_a_response_not_a_failure() {
    let (base, server) = serve("404 Not Found", "text/plain", "not here\n", Duration::ZERO);
    let response = client::send(&get(&base), Duration::from_secs(5)).expect("still a response");
    server.join().ok();

    assert_eq!(response.status, 404);
    assert_eq!(response.status_text, "Not Found");
    assert!(!response.is_json());
    assert_eq!(response.display_body(), "not here\n");
    assert_eq!(response.suggested_extension(), "txt");
}

#[test]
fn a_slow_server_times_out_with_a_plain_message() {
    let (base, server) = json_server(Duration::from_secs(3));
    let error = client::send(&get(&base), Duration::from_millis(200)).expect_err("must time out");
    assert_eq!(error, "timed out");
    server.join().ok();
}

#[test]
fn an_unreachable_port_is_reported_plainly() {
    // Linux and macOS refuse the connection to port 1; Windows drops it and
    // the request times out instead. Either way it is a short, readable
    // message, which is the property worth asserting rather than which of
    // the two classifications arrives.
    let error =
        client::send(&get("http://127.0.0.1:1/"), Duration::from_secs(2)).expect_err("must fail");
    assert!(
        error.starts_with("could not connect") || error == "timed out",
        "unhelpful message: {error}"
    );
    assert!(error.len() < 120, "not a wall of text: {error}");
}
