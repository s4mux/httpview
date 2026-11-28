//! What came back.

use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusClass {
    Informational,
    Success,
    Redirect,
    ClientError,
    ServerError,
    Unknown,
}

impl StatusClass {
    pub fn of(status: u16) -> Self {
        match status {
            100..=199 => StatusClass::Informational,
            200..=299 => StatusClass::Success,
            300..=399 => StatusClass::Redirect,
            400..=499 => StatusClass::ClientError,
            500..=599 => StatusClass::ServerError,
            _ => StatusClass::Unknown,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Response {
    pub status: u16,
    pub status_text: String,
    pub version: String,
    pub headers: Vec<(String, String)>,
    pub body: String,
    /// Size of the body as received, before any pretty-printing.
    pub bytes: usize,
    pub duration: Duration,
    /// Where the request ended up, which differs after a redirect.
    pub final_url: String,
    /// Pretty-printed body, when it parses as JSON.
    pub pretty: Option<String>,
}

impl Response {
    pub fn status_class(&self) -> StatusClass {
        StatusClass::of(self.status)
    }

    pub fn is_json(&self) -> bool {
        self.pretty.is_some()
    }

    /// The body as it should be shown: formatted when it is JSON.
    pub fn display_body(&self) -> &str {
        self.pretty.as_deref().unwrap_or(&self.body)
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    pub fn content_type(&self) -> Option<&str> {
        self.header("content-type")
    }

    pub fn size_label(&self) -> String {
        size_label(self.bytes)
    }

    pub fn duration_label(&self) -> String {
        duration_label(self.duration)
    }

    /// A filename suggestion for saving the body.
    pub fn suggested_extension(&self) -> &'static str {
        if self.is_json() {
            "json"
        } else {
            match self.content_type().unwrap_or("") {
                t if t.contains("html") => "html",
                t if t.contains("xml") => "xml",
                t if t.contains("csv") => "csv",
                _ => "txt",
            }
        }
    }
}

/// Pretty-prints a JSON body, preserving the server's key order.
///
/// `serde_json` is built here with `preserve_order`, so the output reads in
/// the same order the API sent it rather than alphabetically.
pub fn pretty_json(body: &str) -> Option<String> {
    if body.trim().is_empty() {
        return None;
    }
    let value: serde_json::Value = serde_json::from_str(body).ok()?;
    serde_json::to_string_pretty(&value).ok()
}

pub fn size_label(bytes: usize) -> String {
    const KB: usize = 1024;
    const MB: usize = 1024 * KB;
    match bytes {
        b if b < KB => format!("{b} B"),
        b if b < MB => format!("{:.1} kB", b as f64 / KB as f64),
        b => format!("{:.1} MB", b as f64 / MB as f64),
    }
}

pub fn duration_label(duration: Duration) -> String {
    let millis = duration.as_secs_f64() * 1000.0;
    if millis < 1.0 {
        format!("{:.0} \u{b5}s", duration.as_secs_f64() * 1_000_000.0)
    } else if millis < 1000.0 {
        format!("{millis:.0} ms")
    } else {
        format!("{:.2} s", duration.as_secs_f64())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_classes_split_at_the_hundreds() {
        assert_eq!(StatusClass::of(200), StatusClass::Success);
        assert_eq!(StatusClass::of(299), StatusClass::Success);
        assert_eq!(StatusClass::of(301), StatusClass::Redirect);
        assert_eq!(StatusClass::of(404), StatusClass::ClientError);
        assert_eq!(StatusClass::of(503), StatusClass::ServerError);
        assert_eq!(StatusClass::of(999), StatusClass::Unknown);
    }

    #[test]
    fn json_is_pretty_printed() {
        let pretty = pretty_json(r#"{"a":1,"b":[1,2]}"#).expect("valid json");
        assert_eq!(pretty, "{\n  \"a\": 1,\n  \"b\": [\n    1,\n    2\n  ]\n}");
    }

    #[test]
    fn pretty_printing_keeps_the_servers_key_order() {
        // Alphabetical sorting would put "alpha" first; the server sent
        // "zebra" first and that is what should be shown.
        let pretty = pretty_json(r#"{"zebra":1,"alpha":2}"#).expect("valid json");
        let zebra = pretty.find("zebra").expect("zebra present");
        let alpha = pretty.find("alpha").expect("alpha present");
        assert!(zebra < alpha, "key order was not preserved:\n{pretty}");
    }

    #[test]
    fn non_json_is_not_pretty_printed() {
        assert_eq!(pretty_json("<html></html>"), None);
        assert_eq!(pretty_json(""), None);
        assert_eq!(pretty_json("   "), None);
    }

    #[test]
    fn a_bare_json_value_still_counts() {
        assert_eq!(pretty_json("42"), Some("42".to_string()));
        assert_eq!(pretty_json("\"text\""), Some("\"text\"".to_string()));
    }

    #[test]
    fn sizes_are_human_readable() {
        assert_eq!(size_label(0), "0 B");
        assert_eq!(size_label(512), "512 B");
        assert_eq!(size_label(1024), "1.0 kB");
        assert_eq!(size_label(1536), "1.5 kB");
        assert_eq!(size_label(5 * 1024 * 1024), "5.0 MB");
    }

    #[test]
    fn durations_pick_a_sensible_unit() {
        assert_eq!(duration_label(Duration::from_micros(250)), "250 \u{b5}s");
        assert_eq!(duration_label(Duration::from_millis(142)), "142 ms");
        assert_eq!(duration_label(Duration::from_millis(1500)), "1.50 s");
    }

    #[test]
    fn headers_are_looked_up_case_insensitively() {
        let response = Response {
            status: 200,
            status_text: "OK".into(),
            version: "HTTP/1.1".into(),
            headers: vec![("Content-Type".into(), "application/json".into())],
            body: "{}".into(),
            bytes: 2,
            duration: Duration::ZERO,
            final_url: "https://x/".into(),
            pretty: Some("{}".into()),
        };
        assert_eq!(response.content_type(), Some("application/json"));
        assert_eq!(response.header("CONTENT-TYPE"), Some("application/json"));
        assert_eq!(response.header("missing"), None);
        assert_eq!(response.suggested_extension(), "json");
    }
}
