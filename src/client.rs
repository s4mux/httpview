//! Sending the request.
//!
//! Blocking `reqwest` on a worker thread rather than async: the UI only ever
//! has one request in flight, so a runtime would buy nothing and cost a lot
//! of plumbing.

use crate::request::{self, Request};
use crate::response::{pretty_json, Response};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// Installs the TLS crypto provider. Safe to call more than once.
///
/// reqwest is built with `rustls-no-provider` and `ring` so that no C
/// toolchain beyond a compiler is needed: the default provider, `aws-lc-rs`,
/// drags in cmake and makes cross-compiling to arm64 and musl painful.
pub fn init_tls() {
    static DONE: OnceLock<()> = OnceLock::new();
    DONE.get_or_init(|| {
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
}

fn client(timeout: Duration) -> reqwest::blocking::Client {
    reqwest::blocking::Client::builder()
        .timeout(timeout)
        .user_agent(concat!("httpview/", env!("CARGO_PKG_VERSION")))
        .build()
        .unwrap_or_else(|_| reqwest::blocking::Client::new())
}

/// Builds the URL that will actually be requested.
///
/// Encoding is left to the `url` crate rather than hand-rolled, so what is
/// displayed and what is sent cannot drift apart.
pub fn build_url(req: &Request) -> Result<reqwest::Url, String> {
    let expanded = request::expand_from_env(req.url.trim());
    if !expanded.is_complete() {
        return Err(missing_message(&expanded.missing));
    }
    if expanded.text.is_empty() {
        return Err("no URL".to_string());
    }
    // A bare host is almost always meant as http://host.
    let candidate = if expanded.text.contains("://") {
        expanded.text.clone()
    } else {
        format!("http://{}", expanded.text)
    };

    let mut url = reqwest::Url::parse(&candidate).map_err(|e| format!("bad URL: {e}"))?;
    let pairs: Vec<(String, String)> = {
        let mut out = Vec::new();
        for pair in req.enabled_query() {
            let name = request::expand_from_env(&pair.name);
            let value = request::expand_from_env(&pair.value);
            let mut missing = name.missing.clone();
            missing.extend(value.missing.clone());
            if !missing.is_empty() {
                return Err(missing_message(&missing));
            }
            out.push((name.text, value.text));
        }
        out
    };
    if pairs.is_empty() {
        url.set_query(None);
    } else {
        let mut serializer = url.query_pairs_mut();
        serializer.clear();
        for (name, value) in &pairs {
            serializer.append_pair(name, value);
        }
        drop(serializer);
    }
    Ok(url)
}

fn missing_message(missing: &[String]) -> String {
    if missing.len() == 1 {
        format!("environment variable {} is not set", missing[0])
    } else {
        format!("environment variables not set: {}", missing.join(", "))
    }
}

/// Sends the request and reads the whole response.
pub fn send(req: &Request, timeout: Duration) -> Result<Response, String> {
    init_tls();
    let url = build_url(req)?;

    let method = reqwest::Method::from_bytes(req.method.as_str().as_bytes())
        .map_err(|_| format!("unsupported method {}", req.method.as_str()))?;
    let mut builder = client(timeout).request(method, url);

    let mut has_content_type = false;
    for pair in req.enabled_headers() {
        let name = request::expand_from_env(&pair.name);
        let value = request::expand_from_env(&pair.value);
        let mut missing = name.missing.clone();
        missing.extend(value.missing.clone());
        if !missing.is_empty() {
            return Err(missing_message(&missing));
        }
        if name.text.eq_ignore_ascii_case("content-type") {
            has_content_type = true;
        }
        builder = builder.header(name.text, value.text);
    }

    let body = req.body.trim();
    if req.method.takes_body() && !body.is_empty() {
        let expanded = request::expand_from_env(body);
        if !expanded.is_complete() {
            return Err(missing_message(&expanded.missing));
        }
        if !has_content_type {
            builder = builder.header("content-type", "application/json");
        }
        builder = builder.body(expanded.text);
    }

    let started = Instant::now();
    let response = builder.send().map_err(describe)?;
    let status = response.status();
    let version = format!("{:?}", response.version());
    let final_url = response.url().to_string();
    let headers: Vec<(String, String)> = response
        .headers()
        .iter()
        .map(|(name, value)| {
            (
                name.to_string(),
                value.to_str().unwrap_or("<not valid text>").to_string(),
            )
        })
        .collect();
    let bytes = response.bytes().map_err(describe)?;
    let duration = started.elapsed();

    let body = String::from_utf8_lossy(&bytes).into_owned();
    Ok(Response {
        status: status.as_u16(),
        status_text: status.canonical_reason().unwrap_or("").to_string(),
        version,
        headers,
        pretty: pretty_json(&body),
        bytes: bytes.len(),
        body,
        duration,
        final_url,
    })
}

/// Turns a reqwest error into something worth showing in a status bar.
fn describe(error: reqwest::Error) -> String {
    if error.is_timeout() {
        return "timed out".to_string();
    }
    if error.is_connect() {
        return format!("could not connect: {}", root_cause(&error));
    }
    if error.is_decode() {
        return format!("could not decode the response: {}", root_cause(&error));
    }
    root_cause(&error)
}

fn root_cause(error: &dyn std::error::Error) -> String {
    let mut current = error;
    while let Some(source) = current.source() {
        current = source;
    }
    current.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::request::{Method, Pair};

    fn get(url: &str) -> Request {
        Request {
            method: Method::Get,
            url: url.to_string(),
            ..Request::default()
        }
    }

    #[test]
    fn parameters_are_appended_and_encoded() {
        let mut req = get("https://api.example.com/search");
        req.query.push(Pair::new("q", "hello world"));
        req.query.push(Pair::new("lang", "de&en"));
        let url = build_url(&req).expect("valid");
        assert_eq!(
            url.as_str(),
            "https://api.example.com/search?q=hello+world&lang=de%26en"
        );
    }

    #[test]
    fn disabled_parameters_are_left_out() {
        let mut req = get("https://x/y");
        req.query.push(Pair::new("keep", "1"));
        req.query.push(Pair {
            name: "drop".into(),
            value: "2".into(),
            enabled: false,
        });
        let url = build_url(&req).expect("valid");
        assert_eq!(url.as_str(), "https://x/y?keep=1");
    }

    #[test]
    fn a_query_already_in_the_url_is_replaced_by_the_rows() {
        // The UI absorbs a pasted query into rows; whatever is left in the
        // URL must not be duplicated.
        let mut req = get("https://x/y?stale=1");
        req.query.push(Pair::new("fresh", "2"));
        let url = build_url(&req).expect("valid");
        assert_eq!(url.as_str(), "https://x/y?fresh=2");
    }

    #[test]
    fn no_parameters_means_no_question_mark() {
        let url = build_url(&get("https://x/y")).expect("valid");
        assert_eq!(url.as_str(), "https://x/y");
    }

    #[test]
    fn a_bare_host_is_assumed_to_be_http() {
        let url = build_url(&get("localhost:8080/health")).expect("valid");
        assert_eq!(url.as_str(), "http://localhost:8080/health");
    }

    #[test]
    fn an_unset_variable_is_refused_by_name_rather_than_sent() {
        let req = get("https://$NOT_SET_ANYWHERE_12345/x");
        let error = build_url(&req).expect_err("must refuse");
        assert!(
            error.contains("NOT_SET_ANYWHERE_12345"),
            "the variable is named: {error}"
        );
    }

    #[test]
    fn an_empty_url_is_refused() {
        assert!(build_url(&get("   ")).is_err());
    }

    #[test]
    fn a_nonsense_url_is_refused_with_a_reason() {
        let error = build_url(&get("http://")).expect_err("must refuse");
        assert!(error.starts_with("bad URL"), "got: {error}");
    }
}
