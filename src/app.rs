//! Application state and input handling.
//!
//! Modal, like a vim or lazygit: in normal mode single letters are commands,
//! and text only goes into a field once you have opened it for editing. That
//! avoids fighting over keys between "type a URL" and "send the request".

use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use crate::client;
use crate::fuzzy;
use crate::highlight::{ColorDepth, Highlighter};
use crate::history::History;
use crate::input::{Input, TextArea};
use crate::request::{self, Method, Pair, Request};
use crate::response::Response;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    Url,
    Request,
    Response,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequestTab {
    Query,
    Headers,
    Body,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResponseTab {
    Body,
    Headers,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PairCell {
    Name,
    Value,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Normal,
    EditUrl,
    EditPair,
    EditBody,
    History,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusKind {
    Info,
    Error,
}

/// How long a message holds the status bar before the key hints return.
const INFO_LIFETIME: Duration = Duration::from_secs(4);
const ERROR_LIFETIME: Duration = Duration::from_secs(10);
/// How many completions to offer under the URL.
pub const COMPLETION_ROWS: usize = 8;
pub const MIN_INTERVAL: Duration = Duration::from_secs(1);
pub const MAX_INTERVAL: Duration = Duration::from_secs(3600);

pub struct Status {
    pub text: String,
    pub kind: StatusKind,
    shown_at: Instant,
}

impl Status {
    fn info(text: impl Into<String>) -> Self {
        Status {
            text: text.into(),
            kind: StatusKind::Info,
            shown_at: Instant::now(),
        }
    }

    fn error(text: impl Into<String>) -> Self {
        Status {
            text: text.into(),
            kind: StatusKind::Error,
            shown_at: Instant::now(),
        }
    }

    /// Transient messages give the key hints back by themselves.
    pub fn is_visible(&self) -> bool {
        if self.text.is_empty() {
            return false;
        }
        let lifetime = match self.kind {
            StatusKind::Info => INFO_LIFETIME,
            StatusKind::Error => ERROR_LIFETIME,
        };
        self.shown_at.elapsed() < lifetime
    }
}

/// A finished request, handed back from the worker thread.
pub enum Message {
    Finished {
        request: Request,
        result: Result<Response, String>,
        /// `false` for auto-refresh, which is deliberately kept out of the
        /// history so it cannot drown out what you actually did.
        manual: bool,
    },
}

pub struct Options {
    pub request: Request,
    pub timeout: Duration,
    pub interval: Duration,
    pub auto_refresh: bool,
    pub highlight: bool,
    pub theme: String,
    pub depth: ColorDepth,
    pub history_path: Option<std::path::PathBuf>,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            request: Request::default(),
            timeout: Duration::from_secs(30),
            interval: Duration::from_secs(5),
            auto_refresh: false,
            highlight: true,
            theme: crate::highlight::DEFAULT_THEME.to_string(),
            depth: ColorDepth::detect(),
            history_path: None,
        }
    }
}

pub struct App {
    pub request: Request,
    pub focus: Focus,
    pub request_tab: RequestTab,
    pub response_tab: ResponseTab,
    pub mode: Mode,

    pub url_input: Input,
    pub pair_input: Input,
    pub pair_cell: PairCell,
    pub body: TextArea,

    pub query_selected: usize,
    pub headers_selected: usize,

    pub response: Option<Response>,
    pub error: Option<String>,
    pub in_flight: bool,
    pub response_scroll: usize,
    pub response_rows_visible: usize,

    pub history: History,
    /// Ranked history entries offered while typing a URL.
    pub completion: Vec<fuzzy::Match>,
    pub completion_selected: usize,

    pub history_filter: Input,
    pub history_matches: Vec<fuzzy::Match>,
    pub history_selected: usize,
    pub history_rows_visible: usize,

    pub auto_refresh: bool,
    pub interval: Duration,
    last_sent: Option<Instant>,

    pub highlighter: Highlighter,
    pub status: Status,
    pub show_help: bool,
    pub quit: bool,
    pub timeout: Duration,
}

impl App {
    pub fn new(options: Options) -> anyhow::Result<Self> {
        let highlighter = Highlighter::new(&options.theme, options.highlight, options.depth)?;
        let history = match &options.history_path {
            Some(path) => History::load_from(path),
            None => History::load(),
        };
        let mut app = App {
            url_input: Input::new(&options.request.url),
            body: TextArea::new(&options.request.body),
            request: options.request,
            focus: Focus::Url,
            request_tab: RequestTab::Query,
            response_tab: ResponseTab::Body,
            mode: Mode::Normal,
            pair_input: Input::default(),
            pair_cell: PairCell::Name,
            query_selected: 0,
            headers_selected: 0,
            response: None,
            error: None,
            in_flight: false,
            response_scroll: 0,
            response_rows_visible: 0,
            completion: Vec::new(),
            completion_selected: 0,
            history_filter: Input::default(),
            history_matches: Vec::new(),
            history_selected: 0,
            history_rows_visible: 0,
            auto_refresh: options.auto_refresh,
            interval: options.interval.clamp(MIN_INTERVAL, MAX_INTERVAL),
            last_sent: None,
            highlighter,
            status: Status::info(String::new()),
            show_help: false,
            quit: false,
            timeout: options.timeout,
            history,
        };
        if let Some(problem) = app.history.load_error.clone() {
            app.status = Status::error(problem);
        }
        Ok(app)
    }

    // --- sending ----------------------------------------------------------

    pub fn send(&mut self, tx: &Sender<Message>, manual: bool) {
        if self.in_flight {
            return;
        }
        self.commit_fields();
        self.request.tidy();
        if self.request.url.trim().is_empty() {
            self.status = Status::error("no URL — press u to type one");
            return;
        }

        self.in_flight = true;
        self.last_sent = Some(Instant::now());
        if manual {
            self.status = Status::info(String::new());
        }

        let request = self.request.clone();
        let timeout = self.timeout;
        let tx = tx.clone();
        std::thread::spawn(move || {
            let result = client::send(&request, timeout);
            let _ = tx.send(Message::Finished {
                request,
                result,
                manual,
            });
        });
    }

    pub fn handle_message(&mut self, message: Message) {
        match message {
            Message::Finished {
                request,
                result,
                manual,
            } => {
                self.in_flight = false;
                match result {
                    Ok(response) => {
                        let status = response.status;
                        let millis = response.duration.as_millis() as u64;
                        self.response_scroll = 0;
                        self.error = None;
                        self.response = Some(response);
                        if manual {
                            self.history.record(&request, Some(status), Some(millis));
                            self.persist_history();
                        }
                    }
                    Err(problem) => {
                        self.error = Some(problem.clone());
                        self.status = Status::error(problem);
                        if manual {
                            self.history.record(&request, None, None);
                            self.persist_history();
                        }
                    }
                }
            }
        }
    }

    fn persist_history(&mut self) {
        if let Err(err) = self.history.save() {
            self.status = Status::error(format!("could not write the history: {err}"));
        }
    }

    /// Fires an auto-refresh when one is due. Call once per event loop turn.
    pub fn tick(&mut self, tx: &Sender<Message>) {
        if !self.auto_refresh || self.in_flight {
            return;
        }
        let due = match self.last_sent {
            Some(last) => last.elapsed() >= self.interval,
            None => true,
        };
        if due {
            self.send(tx, false);
        }
    }

    /// Seconds until the next auto-refresh, for the title bar.
    pub fn next_refresh_in(&self) -> Option<Duration> {
        if !self.auto_refresh {
            return None;
        }
        let last = self.last_sent?;
        Some(self.interval.saturating_sub(last.elapsed()))
    }

    // --- fields -----------------------------------------------------------

    /// Copies whatever is being edited back into the request.
    fn commit_fields(&mut self) {
        self.request.url = self.url_input.text();
        self.request.absorb_url_query();
        self.url_input = Input::new(&self.request.url);
        self.request.body = self.body.text();
    }

    fn rows(&self) -> &Vec<Pair> {
        match self.request_tab {
            RequestTab::Headers => &self.request.headers,
            _ => &self.request.query,
        }
    }

    fn rows_mut(&mut self) -> &mut Vec<Pair> {
        match self.request_tab {
            RequestTab::Headers => &mut self.request.headers,
            _ => &mut self.request.query,
        }
    }

    pub fn selected_row(&self) -> usize {
        match self.request_tab {
            RequestTab::Headers => self.headers_selected,
            _ => self.query_selected,
        }
    }

    fn set_selected_row(&mut self, index: usize) {
        match self.request_tab {
            RequestTab::Headers => self.headers_selected = index,
            _ => self.query_selected = index,
        }
    }

    fn clamp_rows(&mut self) {
        let len = self.rows().len();
        let index = self.selected_row();
        let clamped = if len == 0 { 0 } else { index.min(len - 1) };
        self.set_selected_row(clamped);
    }

    // --- history and completion -------------------------------------------

    fn refresh_completion(&mut self) {
        let typed = self.url_input.text();
        let labels = self.history.labels();
        self.completion = fuzzy::rank(&typed, &labels);
        self.completion.truncate(COMPLETION_ROWS);
        self.completion_selected = 0;
    }

    fn refresh_history_matches(&mut self) {
        let labels = self.history.labels();
        self.history_matches = fuzzy::rank(&self.history_filter.text(), &labels);
        self.history_selected = 0;
    }

    /// Loads a stored request into the editor.
    pub fn load_history_entry(&mut self, index: usize) -> bool {
        let Some(entry) = self.history.entries().get(index) else {
            return false;
        };
        self.request = entry.request.clone();
        self.url_input = Input::new(&self.request.url);
        self.body = TextArea::new(&self.request.body);
        self.query_selected = 0;
        self.headers_selected = 0;
        true
    }

    // --- input ------------------------------------------------------------

    pub fn handle_key(&mut self, key: Key, tx: &Sender<Message>) {
        if self.show_help {
            match key {
                Key::Quit => self.quit = true,
                _ => self.show_help = false,
            }
            return;
        }
        match self.mode {
            Mode::Normal => self.key_normal(key, tx),
            Mode::EditUrl => self.key_edit_url(key, tx),
            Mode::EditPair => self.key_edit_pair(key),
            Mode::EditBody => self.key_edit_body(key),
            Mode::History => self.key_history(key, tx),
        }
    }

    fn key_normal(&mut self, key: Key, tx: &Sender<Message>) {
        match key {
            Key::Quit | Key::Char('q') => self.quit = true,
            Key::Char('?') => self.show_help = true,
            Key::Enter => self.send(tx, true),
            Key::Char('m') => self.request.method = self.request.method.next(),
            Key::Char('M') => self.request.method = self.request.method.previous(),
            Key::Char('u') => {
                self.focus = Focus::Url;
                self.mode = Mode::EditUrl;
                self.url_input = Input::new(&self.request.url);
                self.refresh_completion();
            }
            Key::Char('1') => self.set_tab(RequestTab::Query),
            Key::Char('2') => self.set_tab(RequestTab::Headers),
            Key::Char('3') => self.set_tab(RequestTab::Body),
            Key::Tab => self.cycle_focus(true),
            Key::BackTab => self.cycle_focus(false),
            Key::Char('v') => {
                self.response_tab = match self.response_tab {
                    ResponseTab::Body => ResponseTab::Headers,
                    ResponseTab::Headers => ResponseTab::Body,
                };
                self.response_scroll = 0;
            }
            Key::Char('a') => self.add_row(),
            Key::Char('d') => self.delete_row(),
            Key::Char('x') => self.toggle_row(),
            Key::Char('i') => self.begin_edit(PairCell::Value),
            Key::Char('I') => self.begin_edit(PairCell::Name),
            Key::Char('f') => self.format_body(),
            Key::Char('r') => self.toggle_auto_refresh(),
            Key::Char('+') => self.adjust_interval(1),
            Key::Char('-') => self.adjust_interval(-1),
            Key::Char('/') => {
                self.mode = Mode::History;
                self.history_filter = Input::default();
                self.refresh_history_matches();
            }
            Key::Char('y') => self.copy_response(),
            Key::Char('H') => self.highlight_toggle(),
            Key::Down | Key::Char('j') => self.step(1),
            Key::Up | Key::Char('k') => self.step(-1),
            Key::PageDown => self.step(self.response_rows_visible.max(1) as isize),
            Key::PageUp => self.step(-(self.response_rows_visible.max(1) as isize)),
            Key::Home | Key::Char('g') => self.jump_to_edge(true),
            Key::End | Key::Char('G') => self.jump_to_edge(false),
            Key::Esc => self.status = Status::info(String::new()),
            _ => {}
        }
    }

    fn key_edit_url(&mut self, key: Key, tx: &Sender<Message>) {
        match key {
            Key::Quit => self.quit = true,
            Key::Esc => {
                self.mode = Mode::Normal;
                self.url_input = Input::new(&self.request.url);
                self.completion.clear();
            }
            Key::Enter => {
                self.commit_fields();
                self.mode = Mode::Normal;
                self.completion.clear();
                self.send(tx, true);
            }
            Key::Tab => {
                // Accept the highlighted completion: the whole stored request,
                // not just its URL, since that is what makes it a shortcut.
                if let Some(found) = self.completion.get(self.completion_selected) {
                    let index = found.index;
                    if self.load_history_entry(index) {
                        self.mode = Mode::Normal;
                        self.completion.clear();
                        self.status = Status::info("loaded from history");
                    }
                }
            }
            Key::Down => self.move_completion(1),
            Key::Up => self.move_completion(-1),
            Key::Char(c) => {
                self.url_input.insert(c);
                self.refresh_completion();
            }
            Key::Paste(text) => {
                self.url_input.insert_str(&text);
                self.refresh_completion();
            }
            Key::Backspace => {
                self.url_input.backspace();
                self.refresh_completion();
            }
            Key::Delete => {
                self.url_input.delete();
                self.refresh_completion();
            }
            Key::DeleteWord => {
                self.url_input.delete_word_back();
                self.refresh_completion();
            }
            Key::Left => self.url_input.left(),
            Key::Right => self.url_input.right(),
            Key::Home => self.url_input.home(),
            Key::End => self.url_input.end(),
            _ => {}
        }
    }

    fn key_edit_pair(&mut self, key: Key) {
        match key {
            Key::Quit => self.quit = true,
            Key::Esc => self.mode = Mode::Normal,
            Key::Enter => {
                self.store_pair_edit();
                self.mode = Mode::Normal;
            }
            Key::Tab => {
                // Hop between name and value without leaving edit mode.
                self.store_pair_edit();
                let next = match self.pair_cell {
                    PairCell::Name => PairCell::Value,
                    PairCell::Value => PairCell::Name,
                };
                self.begin_edit(next);
            }
            Key::Char(c) => self.pair_input.insert(c),
            Key::Paste(text) => self.pair_input.insert_str(&text),
            Key::Backspace => self.pair_input.backspace(),
            Key::Delete => self.pair_input.delete(),
            Key::DeleteWord => self.pair_input.delete_word_back(),
            Key::Left => self.pair_input.left(),
            Key::Right => self.pair_input.right(),
            Key::Home => self.pair_input.home(),
            Key::End => self.pair_input.end(),
            _ => {}
        }
    }

    fn key_edit_body(&mut self, key: Key) {
        match key {
            Key::Quit => self.quit = true,
            Key::Esc => {
                self.request.body = self.body.text();
                self.mode = Mode::Normal;
            }
            Key::Enter => self.body.newline(),
            Key::Char(c) => self.body.insert(c),
            Key::Paste(text) => self.body.insert_str(&text),
            Key::Backspace => self.body.backspace(),
            Key::Delete => self.body.delete(),
            Key::Left => self.body.left(),
            Key::Right => self.body.right(),
            Key::Up => self.body.up(),
            Key::Down => self.body.down(),
            Key::Home => self.body.home(),
            Key::End => self.body.end(),
            Key::Tab => {
                for _ in 0..2 {
                    self.body.insert(' ');
                }
            }
            _ => {}
        }
    }

    fn key_history(&mut self, key: Key, tx: &Sender<Message>) {
        match key {
            Key::Quit => self.quit = true,
            Key::Esc => self.mode = Mode::Normal,
            Key::Enter => {
                // Enter re-runs: that is the whole point of the history.
                if let Some(found) = self.history_matches.get(self.history_selected) {
                    let index = found.index;
                    if self.load_history_entry(index) {
                        self.mode = Mode::Normal;
                        self.send(tx, true);
                    }
                }
            }
            Key::Tab => {
                if let Some(found) = self.history_matches.get(self.history_selected) {
                    let index = found.index;
                    if self.load_history_entry(index) {
                        self.mode = Mode::Normal;
                        self.status = Status::info("loaded, not sent");
                    }
                }
            }
            Key::Down => self.move_history(1),
            Key::Up => self.move_history(-1),
            Key::Char(c) => {
                self.history_filter.insert(c);
                self.refresh_history_matches();
            }
            Key::Paste(text) => {
                self.history_filter.insert_str(&text);
                self.refresh_history_matches();
            }
            Key::Backspace => {
                self.history_filter.backspace();
                self.refresh_history_matches();
            }
            Key::DeleteWord => {
                self.history_filter.delete_word_back();
                self.refresh_history_matches();
            }
            _ => {}
        }
    }

    // --- commands ---------------------------------------------------------

    fn set_tab(&mut self, tab: RequestTab) {
        self.request_tab = tab;
        self.focus = Focus::Request;
        self.clamp_rows();
    }

    fn cycle_focus(&mut self, forward: bool) {
        self.focus = match (self.focus, forward) {
            (Focus::Url, true) => Focus::Request,
            (Focus::Request, true) => Focus::Response,
            (Focus::Response, true) => Focus::Url,
            (Focus::Url, false) => Focus::Response,
            (Focus::Request, false) => Focus::Url,
            (Focus::Response, false) => Focus::Request,
        };
    }

    fn add_row(&mut self) {
        if self.request_tab == RequestTab::Body {
            self.status = Status::info("press i to edit the body");
            return;
        }
        self.rows_mut().push(Pair::new("", ""));
        let last = self.rows().len() - 1;
        self.set_selected_row(last);
        self.focus = Focus::Request;
        self.begin_edit(PairCell::Name);
    }

    fn delete_row(&mut self) {
        if self.request_tab == RequestTab::Body {
            return;
        }
        let index = self.selected_row();
        if index < self.rows().len() {
            self.rows_mut().remove(index);
            self.clamp_rows();
        }
    }

    fn toggle_row(&mut self) {
        if self.request_tab == RequestTab::Body {
            return;
        }
        let index = self.selected_row();
        if let Some(row) = self.rows_mut().get_mut(index) {
            row.enabled = !row.enabled;
        }
    }

    fn begin_edit(&mut self, cell: PairCell) {
        if self.request_tab == RequestTab::Body {
            self.mode = Mode::EditBody;
            self.focus = Focus::Request;
            return;
        }
        let index = self.selected_row();
        let Some(row) = self.rows().get(index) else {
            self.status = Status::info("nothing to edit — press a to add a row");
            return;
        };
        let text = match cell {
            PairCell::Name => row.name.clone(),
            PairCell::Value => row.value.clone(),
        };
        self.pair_cell = cell;
        self.pair_input = Input::new(&text);
        self.mode = Mode::EditPair;
        self.focus = Focus::Request;
    }

    fn store_pair_edit(&mut self) {
        let index = self.selected_row();
        let text = self.pair_input.text();
        let cell = self.pair_cell;
        if let Some(row) = self.rows_mut().get_mut(index) {
            match cell {
                PairCell::Name => row.name = text,
                PairCell::Value => row.value = text,
            }
        }
    }

    fn format_body(&mut self) {
        let text = self.body.text();
        if text.trim().is_empty() {
            return;
        }
        match crate::response::pretty_json(&text) {
            Some(pretty) => {
                self.body.set(&pretty);
                self.request.body = pretty;
                self.status = Status::info("body formatted");
            }
            None => self.status = Status::error("the body is not valid JSON"),
        }
    }

    fn toggle_auto_refresh(&mut self) {
        self.auto_refresh = !self.auto_refresh;
        self.status = if self.auto_refresh {
            Status::info(format!("auto-refresh every {}s", self.interval.as_secs()))
        } else {
            Status::info("auto-refresh off")
        };
    }

    fn adjust_interval(&mut self, steps: i64) {
        let current = self.interval.as_secs() as i64;
        // Coarser steps once the interval is long, so getting to a minute
        // does not take sixty keystrokes.
        let step = match current {
            0..=9 => 1,
            10..=59 => 5,
            60..=299 => 30,
            _ => 60,
        };
        let next = (current + steps * step)
            .clamp(MIN_INTERVAL.as_secs() as i64, MAX_INTERVAL.as_secs() as i64);
        self.interval = Duration::from_secs(next as u64);
        self.status = Status::info(format!("interval {}s", next));
    }

    fn highlight_toggle(&mut self) {
        let on = self.highlighter.toggle();
        self.status = Status::info(if on {
            "syntax highlighting on"
        } else {
            "syntax highlighting off"
        });
    }

    fn copy_response(&mut self) {
        let Some(response) = &self.response else {
            self.status = Status::error("no response to copy");
            return;
        };
        let text = response.display_body().to_string();
        self.status = match crate::clipboard::copy(&text) {
            Ok(tool) => Status::info(format!("copied the body to the clipboard ({tool})")),
            Err(err) => Status::error(err.to_string()),
        };
    }

    // --- movement ---------------------------------------------------------

    fn step(&mut self, delta: isize) {
        match self.focus {
            Focus::Response => {
                let height = self.response_rows_visible.max(1);
                let total = self.response_line_count();
                let max = total.saturating_sub(height);
                let next = (self.response_scroll as isize + delta).clamp(0, max as isize);
                self.response_scroll = next as usize;
            }
            Focus::Request if self.request_tab != RequestTab::Body => {
                let len = self.rows().len();
                if len == 0 {
                    return;
                }
                let next = (self.selected_row() as isize + delta).clamp(0, len as isize - 1);
                self.set_selected_row(next as usize);
            }
            _ => {}
        }
    }

    fn jump_to_edge(&mut self, top: bool) {
        match self.focus {
            Focus::Response => {
                let height = self.response_rows_visible.max(1);
                self.response_scroll = if top {
                    0
                } else {
                    self.response_line_count().saturating_sub(height)
                };
            }
            Focus::Request if self.request_tab != RequestTab::Body => {
                let target = if top {
                    0
                } else {
                    self.rows().len().saturating_sub(1)
                };
                self.set_selected_row(target);
            }
            _ => {}
        }
    }

    fn move_completion(&mut self, delta: isize) {
        if self.completion.is_empty() {
            return;
        }
        let last = self.completion.len() as isize - 1;
        self.completion_selected =
            (self.completion_selected as isize + delta).clamp(0, last) as usize;
    }

    fn move_history(&mut self, delta: isize) {
        if self.history_matches.is_empty() {
            return;
        }
        let last = self.history_matches.len() as isize - 1;
        self.history_selected = (self.history_selected as isize + delta).clamp(0, last) as usize;
    }

    /// Lines the response pane would draw, for scroll limits.
    pub fn response_line_count(&self) -> usize {
        match (&self.response, self.response_tab) {
            (Some(response), ResponseTab::Body) => response.display_body().lines().count(),
            (Some(response), ResponseTab::Headers) => response.headers.len(),
            (None, _) => 0,
        }
    }

    /// Whether a sensitive header holds a literal value rather than a
    /// placeholder, which the UI warns about.
    pub fn leaks_a_secret(&self) -> bool {
        self.request.headers.iter().any(|pair| {
            pair.enabled
                && request::is_sensitive_header(&pair.name)
                && !pair.value.trim().is_empty()
                && !request::is_placeholder(&pair.value)
        })
    }

    pub fn method(&self) -> Method {
        self.request.method
    }
}

/// Input events, decoupled from the terminal backend.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Paste(String),
    Enter,
    Esc,
    Tab,
    BackTab,
    Backspace,
    Delete,
    /// Ctrl-W
    DeleteWord,
    Up,
    Down,
    Left,
    Right,
    PageUp,
    PageDown,
    Home,
    End,
    /// Ctrl-C: quit whatever the mode.
    Quit,
}
