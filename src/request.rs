//! The request being edited: method, URL, query parameters, headers, body.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Method {
    Get,
    Post,
    Put,
    Patch,
    Delete,
    Head,
    Options,
}

impl Method {
    pub const ALL: [Method; 7] = [
        Method::Get,
        Method::Post,
        Method::Put,
        Method::Patch,
        Method::Delete,
        Method::Head,
        Method::Options,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Method::Get => "GET",
            Method::Post => "POST",
            Method::Put => "PUT",
            Method::Patch => "PATCH",
            Method::Delete => "DELETE",
            Method::Head => "HEAD",
            Method::Options => "OPTIONS",
        }
    }

    /// Whether a JSON body is meaningful for this method.
    pub fn takes_body(self) -> bool {
        matches!(self, Method::Post | Method::Put | Method::Patch)
    }

    pub fn next(self) -> Self {
        let i = Self::ALL.iter().position(|m| *m == self).unwrap_or(0);
        Self::ALL[(i + 1) % Self::ALL.len()]
    }

    pub fn previous(self) -> Self {
        let i = Self::ALL.iter().position(|m| *m == self).unwrap_or(0);
        Self::ALL[(i + Self::ALL.len() - 1) % Self::ALL.len()]
    }
}

/// A name/value row, which is what query parameters and headers both are.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pair {
    pub name: String,
    pub value: String,
    /// Disabled rows stay in the list but are left out of the request.
    #[serde(default = "enabled_by_default")]
    pub enabled: bool,
}

fn enabled_by_default() -> bool {
    true
}

impl Pair {
    pub fn new(name: impl Into<String>, value: impl Into<String>) -> Self {
        Pair {
            name: name.into(),
            value: value.into(),
            enabled: true,
        }
    }

    pub fn is_blank(&self) -> bool {
        self.name.trim().is_empty() && self.value.trim().is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Request {
    pub method: Method,
    pub url: String,
    #[serde(default)]
    pub query: Vec<Pair>,
    #[serde(default)]
    pub headers: Vec<Pair>,
    #[serde(default)]
    pub body: String,
}

impl Default for Request {
    fn default() -> Self {
        Request {
            method: Method::Get,
            url: String::new(),
            query: Vec::new(),
            headers: Vec::new(),
            body: String::new(),
        }
    }
}

impl Request {
    /// Moves a query string typed into the URL over to the parameter list.
    ///
    /// Pasting a full URL is the common case, and having the parameters show
    /// up as editable rows is most of why this tool exists.
    pub fn absorb_url_query(&mut self) {
        let Some((base, query)) = self.url.split_once('?') else {
            return;
        };
        let base = base.to_string();
        let query = query.to_string();
        self.url = base;
        for part in query.split('&') {
            if part.is_empty() {
                continue;
            }
            let (name, value) = match part.split_once('=') {
                Some((n, v)) => (n, v),
                None => (part, ""),
            };
            self.query
                .push(Pair::new(percent_decode(name), percent_decode(value)));
        }
    }

    pub fn enabled_query(&self) -> impl Iterator<Item = &Pair> {
        self.query
            .iter()
            .filter(|p| p.enabled && !p.name.trim().is_empty())
    }

    pub fn enabled_headers(&self) -> impl Iterator<Item = &Pair> {
        self.headers
            .iter()
            .filter(|p| p.enabled && !p.name.trim().is_empty())
    }

    /// Drops rows the user left completely empty.
    pub fn tidy(&mut self) {
        self.query.retain(|p| !p.is_blank());
        self.headers.retain(|p| !p.is_blank());
    }
}

/// Minimal percent-decoding, enough for query strings pasted into the URL.
fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
                match u8::from_str_radix(hex, 16) {
                    Ok(byte) => {
                        out.push(byte);
                        i += 3;
                    }
                    Err(_) => {
                        out.push(bytes[i]);
                        i += 1;
                    }
                }
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            byte => {
                out.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The result of substituting environment variables into a value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Expansion {
    pub text: String,
    /// Variables that were referenced but are not set.
    pub missing: Vec<String>,
}

impl Expansion {
    pub fn is_complete(&self) -> bool {
        self.missing.is_empty()
    }
}

/// Substitutes `$NAME` and `${NAME}` from the environment; `$$` is a literal
/// dollar sign.
///
/// This is what keeps secrets out of the history file: the stored request
/// holds `Bearer $API_TOKEN`, and only the running process ever sees the
/// token itself.
pub fn expand(value: &str, lookup: &dyn Fn(&str) -> Option<String>) -> Expansion {
    let mut text = String::with_capacity(value.len());
    let mut missing = Vec::new();
    let chars: Vec<char> = value.chars().collect();
    let mut i = 0;

    while i < chars.len() {
        if chars[i] != '$' {
            text.push(chars[i]);
            i += 1;
            continue;
        }
        // `$$` escapes a dollar sign.
        if chars.get(i + 1) == Some(&'$') {
            text.push('$');
            i += 2;
            continue;
        }
        let braced = chars.get(i + 1) == Some(&'{');
        let start = if braced { i + 2 } else { i + 1 };
        let mut end = start;
        while end < chars.len() {
            let c = chars[end];
            let valid = c.is_ascii_alphanumeric() || c == '_';
            if !valid {
                break;
            }
            end += 1;
        }
        let name: String = chars[start..end].iter().collect();
        if name.is_empty() || (braced && chars.get(end) != Some(&'}')) {
            // Not a reference after all; keep the text as typed.
            text.push('$');
            i += 1;
            continue;
        }
        match lookup(&name) {
            Some(found) => text.push_str(&found),
            None => {
                if !missing.contains(&name) {
                    missing.push(name.clone());
                }
                // Leave the reference visible so the mistake is obvious.
                if braced {
                    text.push_str(&format!("${{{name}}}"));
                } else {
                    text.push_str(&format!("${name}"));
                }
            }
        }
        i = if braced { end + 1 } else { end };
    }

    Expansion { text, missing }
}

/// Expands from the real environment.
pub fn expand_from_env(value: &str) -> Expansion {
    expand(value, &|name| std::env::var(name).ok())
}

/// `true` when a value still refers to a variable, i.e. holds no secret.
pub fn is_placeholder(value: &str) -> bool {
    let expansion = expand(value, &|_| None);
    !expansion.missing.is_empty()
}

/// Header names whose literal values are worth warning about.
pub fn is_sensitive_header(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "authorization" | "cookie" | "proxy-authorization" | "x-api-key" | "api-key"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |name| {
            pairs
                .iter()
                .find(|(k, _)| *k == name)
                .map(|(_, v)| v.to_string())
        }
    }

    #[test]
    fn methods_cycle_both_ways() {
        assert_eq!(Method::Get.next(), Method::Post);
        assert_eq!(Method::Get.previous(), Method::Options);
        assert_eq!(Method::Options.next(), Method::Get);
    }

    #[test]
    fn only_write_methods_take_a_body() {
        assert!(Method::Post.takes_body());
        assert!(Method::Put.takes_body());
        assert!(Method::Patch.takes_body());
        assert!(!Method::Get.takes_body());
        assert!(!Method::Delete.takes_body());
    }

    #[test]
    fn a_pasted_url_splits_into_parameters() {
        let mut request = Request {
            url: "https://api.example.com/users?page=2&per_page=50".into(),
            ..Request::default()
        };
        request.absorb_url_query();
        assert_eq!(request.url, "https://api.example.com/users");
        assert_eq!(request.query.len(), 2);
        assert_eq!(request.query[0], Pair::new("page", "2"));
        assert_eq!(request.query[1], Pair::new("per_page", "50"));
    }

    #[test]
    fn absorbed_parameters_are_percent_decoded() {
        let mut request = Request {
            url: "https://x/y?q=hello%20world&tag=a%2Bb&plus=a+b&bare".into(),
            ..Request::default()
        };
        request.absorb_url_query();
        assert_eq!(request.query[0], Pair::new("q", "hello world"));
        assert_eq!(request.query[1], Pair::new("tag", "a+b"));
        assert_eq!(request.query[2], Pair::new("plus", "a b"));
        assert_eq!(request.query[3], Pair::new("bare", ""));
    }

    #[test]
    fn a_url_without_a_query_is_left_alone() {
        let mut request = Request {
            url: "https://api.example.com/users".into(),
            ..Request::default()
        };
        request.absorb_url_query();
        assert_eq!(request.url, "https://api.example.com/users");
        assert!(request.query.is_empty());
    }

    #[test]
    fn variables_are_substituted() {
        let lookup = env(&[("API_TOKEN", "secret-value")]);
        let result = expand("Bearer $API_TOKEN", &lookup);
        assert_eq!(result.text, "Bearer secret-value");
        assert!(result.is_complete());
    }

    #[test]
    fn braced_variables_work_next_to_text() {
        let lookup = env(&[("HOST", "example.com")]);
        let result = expand("https://${HOST}/v1", &lookup);
        assert_eq!(result.text, "https://example.com/v1");
        assert!(result.is_complete());
    }

    #[test]
    fn missing_variables_are_reported_and_left_visible() {
        let result = expand("Bearer $NOPE", &env(&[]));
        assert_eq!(result.text, "Bearer $NOPE");
        assert_eq!(result.missing, vec!["NOPE".to_string()]);
        assert!(!result.is_complete());
    }

    #[test]
    fn a_missing_variable_is_only_reported_once() {
        let result = expand("$A/$A", &env(&[]));
        assert_eq!(result.missing, vec!["A".to_string()]);
    }

    #[test]
    fn a_double_dollar_is_a_literal_dollar() {
        let result = expand("cost is $$5", &env(&[]));
        assert_eq!(result.text, "cost is $5");
        assert!(result.is_complete());
    }

    #[test]
    fn a_lone_dollar_is_not_a_reference() {
        let result = expand("100$ and $ ", &env(&[]));
        assert_eq!(result.text, "100$ and $ ");
        assert!(result.is_complete());
    }

    #[test]
    fn an_unclosed_brace_is_not_a_reference() {
        let result = expand("${UNCLOSED", &env(&[("UNCLOSED", "x")]));
        assert_eq!(result.text, "${UNCLOSED");
    }

    #[test]
    fn placeholders_are_recognised() {
        assert!(is_placeholder("Bearer $API_TOKEN"));
        assert!(is_placeholder("${TOKEN}"));
        assert!(!is_placeholder("Bearer eyJhbGciOi.literal.token"));
        assert!(!is_placeholder(""));
    }

    #[test]
    fn sensitive_headers_are_recognised_case_insensitively() {
        assert!(is_sensitive_header("Authorization"));
        assert!(is_sensitive_header("authorization"));
        assert!(is_sensitive_header("  X-Api-Key  "));
        assert!(is_sensitive_header("Cookie"));
        assert!(!is_sensitive_header("Accept"));
    }

    #[test]
    fn disabled_and_nameless_rows_are_left_out() {
        let request = Request {
            query: vec![
                Pair::new("a", "1"),
                Pair {
                    name: "b".into(),
                    value: "2".into(),
                    enabled: false,
                },
                Pair::new("", "3"),
            ],
            ..Request::default()
        };
        let names: Vec<&str> = request.enabled_query().map(|p| p.name.as_str()).collect();
        assert_eq!(names, vec!["a"]);
    }

    #[test]
    fn tidy_removes_only_wholly_empty_rows() {
        let mut request = Request {
            query: vec![Pair::new("", ""), Pair::new("keep", "")],
            headers: vec![Pair::new("", "  ")],
            ..Request::default()
        };
        request.tidy();
        assert_eq!(request.query.len(), 1);
        assert_eq!(request.query[0].name, "keep");
        assert!(request.headers.is_empty());
    }
}
