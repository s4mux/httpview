//! The local request history.
//!
//! Stored as JSON Lines so a half-written file costs one entry rather than
//! the lot, and so appending is cheap. Requests are stored exactly as typed,
//! which means a header holding `Bearer $API_TOKEN` keeps the placeholder and
//! the file never sees the token.

use crate::request::Request;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Entries beyond this are dropped, oldest first.
pub const LIMIT: usize = 500;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Entry {
    pub request: Request,
    /// Status of the last response, when there was one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_status: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_duration_ms: Option<u64>,
    /// Unix seconds of the last send.
    pub last_sent: i64,
    /// How often this request has been sent.
    pub count: u32,
}

impl Entry {
    /// One-line form, and the text the fuzzy matcher sees.
    pub fn label(&self) -> String {
        let mut label = format!("{} {}", self.request.method.as_str(), self.request.url);
        let params: Vec<String> = self
            .request
            .enabled_query()
            .map(|p| format!("{}={}", p.name, p.value))
            .collect();
        if !params.is_empty() {
            label.push('?');
            label.push_str(&params.join("&"));
        }
        label
    }
}

/// Identity for de-duplication: the same call, however often it is repeated.
fn key(request: &Request) -> String {
    let params: Vec<String> = request
        .enabled_query()
        .map(|p| format!("{}={}", p.name, p.value))
        .collect();
    format!(
        "{} {} ?{} #{}",
        request.method.as_str(),
        request.url.trim(),
        params.join("&"),
        request.body.trim()
    )
}

pub struct History {
    path: PathBuf,
    /// Newest first.
    entries: Vec<Entry>,
    /// Set when the file could not be read, so the UI can say so.
    pub load_error: Option<String>,
}

impl History {
    /// Where the history lives.
    ///
    /// `HTTPVIEW_HISTORY` overrides it, which is what the tests use and what
    /// lets you keep separate histories per project.
    pub fn default_path() -> PathBuf {
        if let Ok(path) = std::env::var("HTTPVIEW_HISTORY") {
            if !path.trim().is_empty() {
                return PathBuf::from(path);
            }
        }
        let base = dirs::data_dir().unwrap_or_else(|| PathBuf::from("."));
        base.join("httpview").join("history.jsonl")
    }

    pub fn load() -> Self {
        Self::load_from(Self::default_path())
    }

    pub fn load_from(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let mut history = History {
            path,
            entries: Vec::new(),
            load_error: None,
        };
        match std::fs::read_to_string(&history.path) {
            Ok(text) => {
                let mut skipped = 0;
                for line in text.lines() {
                    if line.trim().is_empty() {
                        continue;
                    }
                    match serde_json::from_str::<Entry>(line) {
                        Ok(entry) => history.entries.push(entry),
                        Err(_) => skipped += 1,
                    }
                }
                if skipped > 0 {
                    history.load_error =
                        Some(format!("{skipped} unreadable history entries were skipped"));
                }
            }
            // A missing file is the normal first-run case, not an error.
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => history.load_error = Some(err.to_string()),
        }
        // Newest first.
        history
            .entries
            .sort_by_key(|entry| std::cmp::Reverse(entry.last_sent));
        history
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Newest first.
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn labels(&self) -> Vec<String> {
        self.entries.iter().map(Entry::label).collect()
    }

    /// Records a send, folding it into an existing entry for the same call.
    pub fn record(&mut self, request: &Request, status: Option<u16>, duration_ms: Option<u64>) {
        let now = now();
        let wanted = key(request);
        if let Some(position) = self.entries.iter().position(|e| key(&e.request) == wanted) {
            let mut entry = self.entries.remove(position);
            entry.count += 1;
            entry.last_sent = now;
            entry.last_status = status;
            entry.last_duration_ms = duration_ms;
            // Keep the latest headers, which may have gained an auth header.
            entry.request = request.clone();
            self.entries.insert(0, entry);
        } else {
            self.entries.insert(
                0,
                Entry {
                    request: request.clone(),
                    last_status: status,
                    last_duration_ms: duration_ms,
                    last_sent: now,
                    count: 1,
                },
            );
        }
        self.entries.truncate(LIMIT);
    }

    pub fn save(&self) -> std::io::Result<()> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut text = String::new();
        for entry in &self.entries {
            match serde_json::to_string(entry) {
                Ok(line) => {
                    text.push_str(&line);
                    text.push('\n');
                }
                Err(_) => continue,
            }
        }
        // Write then rename, so an interrupted save cannot truncate the file.
        let temporary = self.path.with_extension("jsonl.tmp");
        std::fs::write(&temporary, text)?;
        std::fs::rename(&temporary, &self.path)
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::request::{Method, Pair};

    fn request(method: Method, url: &str) -> Request {
        Request {
            method,
            url: url.to_string(),
            ..Request::default()
        }
    }

    fn temp() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("history.jsonl");
        (dir, path)
    }

    #[test]
    fn a_missing_file_is_an_empty_history_not_an_error() {
        let (_dir, path) = temp();
        let history = History::load_from(&path);
        assert!(history.is_empty());
        assert_eq!(history.load_error, None);
    }

    #[test]
    fn entries_survive_a_round_trip() {
        let (_dir, path) = temp();
        let mut history = History::load_from(&path);
        history.record(&request(Method::Get, "https://a/1"), Some(200), Some(42));
        history.save().expect("save");

        let reloaded = History::load_from(&path);
        assert_eq!(reloaded.entries().len(), 1);
        assert_eq!(reloaded.entries()[0].last_status, Some(200));
        assert_eq!(reloaded.entries()[0].last_duration_ms, Some(42));
        assert_eq!(reloaded.entries()[0].count, 1);
    }

    #[test]
    fn repeating_a_request_folds_into_one_entry() {
        let (_dir, path) = temp();
        let mut history = History::load_from(&path);
        let r = request(Method::Get, "https://a/1");
        history.record(&r, Some(200), Some(10));
        history.record(&r, Some(500), Some(20));

        assert_eq!(history.entries().len(), 1, "not two rows for one call");
        assert_eq!(history.entries()[0].count, 2);
        assert_eq!(history.entries()[0].last_status, Some(500), "latest wins");
    }

    #[test]
    fn different_methods_are_different_entries() {
        let (_dir, path) = temp();
        let mut history = History::load_from(&path);
        history.record(&request(Method::Get, "https://a/1"), Some(200), None);
        history.record(&request(Method::Post, "https://a/1"), Some(201), None);
        assert_eq!(history.entries().len(), 2);
    }

    #[test]
    fn different_bodies_are_different_entries() {
        let (_dir, path) = temp();
        let mut history = History::load_from(&path);
        let mut a = request(Method::Post, "https://a/1");
        a.body = "{\"x\":1}".into();
        let mut b = a.clone();
        b.body = "{\"x\":2}".into();
        history.record(&a, None, None);
        history.record(&b, None, None);
        assert_eq!(history.entries().len(), 2);
    }

    #[test]
    fn the_newest_entry_comes_first() {
        let (_dir, path) = temp();
        let mut history = History::load_from(&path);
        history.record(&request(Method::Get, "https://a/old"), None, None);
        history.record(&request(Method::Get, "https://a/new"), None, None);
        assert_eq!(history.entries()[0].request.url, "https://a/new");
    }

    #[test]
    fn history_is_capped() {
        let (_dir, path) = temp();
        let mut history = History::load_from(&path);
        for i in 0..(LIMIT + 25) {
            history.record(&request(Method::Get, &format!("https://a/{i}")), None, None);
        }
        assert_eq!(history.entries().len(), LIMIT);
        // The oldest were dropped, the newest kept.
        assert_eq!(
            history.entries()[0].request.url,
            format!("https://a/{}", LIMIT + 24)
        );
    }

    #[test]
    fn a_corrupt_line_costs_one_entry_not_the_file() {
        let (_dir, path) = temp();
        let good = Entry {
            request: request(Method::Get, "https://a/good"),
            last_status: Some(200),
            last_duration_ms: None,
            last_sent: 1,
            count: 1,
        };
        let text = format!(
            "{}\nnot json at all\n{{\"request\": {{}}}}\n",
            serde_json::to_string(&good).unwrap()
        );
        std::fs::write(&path, text).unwrap();

        let history = History::load_from(&path);
        assert_eq!(history.entries().len(), 1);
        assert!(history.load_error.is_some(), "the user is told");
    }

    #[test]
    fn placeholders_are_what_gets_written_not_secrets() {
        let (_dir, path) = temp();
        let mut history = History::load_from(&path);
        let mut r = request(Method::Get, "https://a/1");
        r.headers
            .push(Pair::new("Authorization", "Bearer $API_TOKEN"));
        history.record(&r, None, None);
        history.save().unwrap();

        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("Bearer $API_TOKEN"));
        assert!(!text.contains("secret"), "nothing expanded was stored");
    }

    #[test]
    fn the_label_reads_like_a_request_line() {
        let mut r = request(Method::Get, "https://api.example.com/users");
        r.query.push(Pair::new("page", "2"));
        let entry = Entry {
            request: r,
            last_status: None,
            last_duration_ms: None,
            last_sent: 0,
            count: 1,
        };
        assert_eq!(entry.label(), "GET https://api.example.com/users?page=2");
    }

    #[test]
    fn the_env_variable_overrides_the_path() {
        // Set and restored around the assertion to avoid leaking into others.
        let previous = std::env::var("HTTPVIEW_HISTORY").ok();
        std::env::set_var("HTTPVIEW_HISTORY", "/tmp/httpview-test-history.jsonl");
        assert_eq!(
            History::default_path(),
            PathBuf::from("/tmp/httpview-test-history.jsonl")
        );
        match previous {
            Some(value) => std::env::set_var("HTTPVIEW_HISTORY", value),
            None => std::env::remove_var("HTTPVIEW_HISTORY"),
        }
    }
}
