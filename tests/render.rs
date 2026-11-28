//! Renders the UI and asserts on what was drawn.
//!
//! Run `cargo test --test render -- --nocapture` to see the panes as a
//! terminal would draw them.

use httpview::app::{App, Focus, Message, Mode, Options, RequestTab, ResponseTab};
use httpview::highlight::ColorDepth;
use httpview::request::{Method, Pair, Request};
use httpview::response::Response;
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::style::Color;
use ratatui::Terminal;
use std::collections::HashSet;
use std::time::Duration;

/// Options with the colour depth pinned, so the tests do not depend on
/// whatever terminal happens to run them.
fn options(dir: &tempfile::TempDir) -> Options {
    Options {
        depth: ColorDepth::TrueColor,
        history_path: Some(dir.path().join("history.jsonl")),
        ..Options::default()
    }
}

fn app(dir: &tempfile::TempDir) -> App {
    App::new(options(dir)).expect("app must start")
}

fn temp() -> tempfile::TempDir {
    tempfile::tempdir().expect("temp dir")
}

fn buffer(app: &mut App, width: u16, height: u16) -> Buffer {
    let mut terminal =
        Terminal::new(TestBackend::new(width, height)).expect("backend must initialise");
    terminal
        .draw(|frame| httpview::ui::draw(frame, app))
        .expect("draw must succeed");
    terminal.backend().buffer().clone()
}

fn rows(buffer: &Buffer) -> Vec<String> {
    let area = *buffer.area();
    (0..area.height)
        .map(|y| {
            (0..area.width)
                .map(|x| buffer[(x, y)].symbol().to_string())
                .collect::<String>()
                .trim_end()
                .to_string()
        })
        .collect()
}

fn screen(app: &mut App, width: u16, height: u16) -> String {
    rows(&buffer(app, width, height)).join("\n")
}

fn show(label: &str, app: &mut App, width: u16, height: u16) -> String {
    let text = screen(app, width, height);
    println!("\n--- {label} ---");
    println!("{text}");
    text
}

/// Distinct syntax foregrounds; the rest of the UI only uses named colours.
fn syntax_colours(buffer: &Buffer) -> HashSet<String> {
    buffer
        .content()
        .iter()
        .filter(|cell| matches!(cell.fg, Color::Rgb(..) | Color::Indexed(_)))
        .map(|cell| format!("{:?}", cell.fg))
        .collect()
}

fn json_response() -> Response {
    let body = "{\"zebra\":1,\"alpha\":\"text\",\"nested\":{\"ok\":true}}";
    Response {
        status: 200,
        status_text: "OK".into(),
        version: "HTTP/1.1".into(),
        headers: vec![
            ("content-type".into(), "application/json".into()),
            ("x-request-id".into(), "abc123".into()),
        ],
        pretty: httpview::response::pretty_json(body),
        body: body.to_string(),
        bytes: body.len(),
        duration: Duration::from_millis(142),
        final_url: "http://127.0.0.1:8080/v1/users".into(),
    }
}

fn finish(app: &mut App, response: Response) {
    let (tx, rx) = std::sync::mpsc::channel();
    tx.send(Message::Finished {
        request: app.request.clone(),
        result: Ok(response),
        manual: true,
    })
    .expect("send");
    app.handle_message(rx.recv().expect("recv"));
}

#[test]
fn the_empty_state_says_what_to_do() {
    let dir = temp();
    let mut app = app(&dir);
    let text = show("empty", &mut app, 100, 26);

    assert!(text.contains("httpview"));
    assert!(text.contains("GET"), "the method chip is drawn");
    assert!(text.contains("press u to type a URL"));
    assert!(text.contains("press Enter to send"));
    assert!(text.contains("no query parameters"));
}

#[test]
fn a_response_shows_status_duration_size_and_formatted_json() {
    let dir = temp();
    let mut app = app(&dir);
    app.request.url = "http://127.0.0.1:8080/v1/users".into();
    finish(&mut app, json_response());
    let text = show("response", &mut app, 100, 26);

    assert!(text.contains("200 OK"), "status");
    assert!(text.contains("142 ms"), "duration");
    assert!(text.contains("47 B"), "size");
    assert!(text.contains("application/json"), "content type");
    // Formatted, not the single line that came off the wire.
    assert!(text.contains("  \"zebra\": 1"), "indented:\n{text}");
    let zebra = text.find("zebra").expect("zebra");
    let alpha = text.find("alpha").expect("alpha");
    assert!(zebra < alpha, "key order preserved");
}

#[test]
fn the_response_body_is_syntax_highlighted() {
    let dir = temp();
    let mut app = app(&dir);
    finish(&mut app, json_response());
    let colours = syntax_colours(&buffer(&mut app, 100, 26));
    assert!(
        colours.len() >= 3,
        "keys, strings and numbers should differ, got {}",
        colours.len()
    );
}

#[test]
fn headers_have_their_own_view() {
    let dir = temp();
    let mut app = app(&dir);
    finish(&mut app, json_response());
    app.response_tab = ResponseTab::Headers;
    let text = show("response headers", &mut app, 100, 26);
    assert!(text.contains("x-request-id"));
    assert!(text.contains("abc123"));
}

#[test]
fn query_rows_are_listed_with_their_enabled_state() {
    let dir = temp();
    let mut app = app(&dir);
    app.request.query.push(Pair::new("page", "2"));
    app.request.query.push(Pair {
        name: "debug".into(),
        value: "true".into(),
        enabled: false,
    });
    let text = show("query rows", &mut app, 100, 26);
    assert!(text.contains("page"));
    assert!(text.contains("debug"));
    assert!(text.contains('\u{2713}'), "an enabled row is ticked");
    assert!(text.contains('\u{00b7}'), "a disabled row is dotted");
}

#[test]
fn a_literal_secret_is_flagged_but_a_placeholder_is_not() {
    let dir = temp();
    let mut app = app(&dir);
    app.request_tab = RequestTab::Headers;
    app.request
        .headers
        .push(Pair::new("Authorization", "Bearer $API_TOKEN"));
    let safe = show("placeholder header", &mut app, 100, 26);
    assert!(!safe.contains("literal secret"), "placeholders are fine");
    assert!(!app.leaks_a_secret());

    app.request.headers[0].value = "Bearer eyJhbGciOiJIUzI1NiJ9".into();
    let risky = show("literal header", &mut app, 100, 26);
    assert!(risky.contains("literal secret"), "warned in the title bar");
    assert!(risky.contains('\u{26a0}'), "and marked on the row");
    assert!(app.leaks_a_secret());
}

#[test]
fn a_body_on_a_get_is_marked_as_not_sent() {
    let dir = temp();
    let mut app = app(&dir);
    app.request_tab = RequestTab::Body;
    app.request.body = "{\"a\": 1}".into();
    let text = show("body on GET", &mut app, 100, 26);
    assert!(text.contains("not sent with GET"));

    app.request.method = Method::Post;
    let text = screen(&mut app, 100, 26);
    assert!(!text.contains("not sent with"), "POST does send one");
}

#[test]
fn the_history_popup_filters_fuzzily_and_shows_the_outcome() {
    let dir = temp();
    let mut app = app(&dir);
    for (method, url) in [
        (Method::Get, "http://localhost:8080/health"),
        (Method::Post, "http://localhost:8080/v1/orders"),
        (Method::Get, "http://localhost:8080/v1/users"),
    ] {
        let request = Request {
            method,
            url: url.into(),
            ..Request::default()
        };
        app.history.record(&request, Some(200), Some(12));
    }

    app.handle_key(httpview::app::Key::Char('/'), &std::sync::mpsc::channel().0);
    assert_eq!(app.mode, Mode::History);
    let text = show("history", &mut app, 100, 26);
    assert!(text.contains("History (3)"));
    assert!(text.contains("200"), "the last status is shown");

    // "ordrs" is not a substring of anything, but is a subsequence.
    for c in "ordrs".chars() {
        app.handle_key(httpview::app::Key::Char(c), &std::sync::mpsc::channel().0);
    }
    let filtered = show("history filtered", &mut app, 100, 26);
    assert!(filtered.contains("orders"));
    assert!(!filtered.contains("health"), "narrowed down:\n{filtered}");
}

#[test]
fn typing_a_url_offers_completions_from_history() {
    let dir = temp();
    let mut app = app(&dir);
    let stored = Request {
        method: Method::Get,
        url: "http://localhost:8080/v1/users".into(),
        ..Request::default()
    };
    app.history.record(&stored, Some(200), Some(7));

    let (tx, _rx) = std::sync::mpsc::channel();
    app.handle_key(httpview::app::Key::Char('u'), &tx);
    assert_eq!(app.mode, Mode::EditUrl);
    for c in "usrs".chars() {
        app.handle_key(httpview::app::Key::Char(c), &tx);
    }
    let text = show("completion", &mut app, 100, 26);
    assert!(text.contains("from history"));
    assert!(text.contains("/v1/users"));

    // Tab accepts the whole stored request, not just its URL.
    app.handle_key(httpview::app::Key::Tab, &tx);
    assert_eq!(app.mode, Mode::Normal);
    assert_eq!(app.request.url, "http://localhost:8080/v1/users");
}

#[test]
fn auto_refresh_is_announced_in_the_title_bar() {
    let dir = temp();
    let mut app = app(&dir);
    let (tx, _rx) = std::sync::mpsc::channel();
    app.handle_key(httpview::app::Key::Char('r'), &tx);
    assert!(app.auto_refresh);
    let text = show("auto refresh", &mut app, 100, 26);
    assert!(text.contains("auto-refresh 5s"), "got:\n{text}");

    app.handle_key(httpview::app::Key::Char('+'), &tx);
    assert_eq!(app.interval, Duration::from_secs(6));
    app.handle_key(httpview::app::Key::Char('-'), &tx);
    app.handle_key(httpview::app::Key::Char('-'), &tx);
    assert_eq!(app.interval, Duration::from_secs(4));
}

#[test]
fn the_help_popup_lists_the_keys() {
    let dir = temp();
    let mut app = app(&dir);
    app.show_help = true;
    let text = show("help", &mut app, 100, 30);
    assert!(text.contains("Keys"));
    assert!(text.contains("send the request"));
    assert!(text.contains("$VAR"), "the placeholder rule is documented");
}

#[test]
fn an_error_is_shown_where_the_body_would_be() {
    let dir = temp();
    let mut app = app(&dir);
    let (tx, rx) = std::sync::mpsc::channel();
    tx.send(Message::Finished {
        request: app.request.clone(),
        result: Err("could not connect: connection refused".into()),
        manual: true,
    })
    .unwrap();
    app.handle_message(rx.recv().unwrap());

    let text = show("error", &mut app, 100, 26);
    assert!(text.contains("could not connect"));
}

#[test]
fn colour_depth_decides_what_the_terminal_is_sent() {
    // The lesson from the sibling project: a 256-colour terminal must never
    // be sent 24-bit colour, and ratatui's buffer happily stores it.
    let dir = temp();
    let is_rgb = |c: &Color| matches!(c, Color::Rgb(..));
    let is_indexed = |c: &Color| matches!(c, Color::Indexed(_));
    let count =
        |b: &Buffer, kind: fn(&Color) -> bool| b.content().iter().filter(|c| kind(&c.fg)).count();

    for (depth, rgb_expected, indexed_expected) in [
        (ColorDepth::TrueColor, true, false),
        (ColorDepth::Ansi256, false, true),
        (ColorDepth::Ansi16, false, false),
    ] {
        let mut app = App::new(Options {
            depth,
            history_path: Some(dir.path().join("history.jsonl")),
            ..Options::default()
        })
        .expect("app");
        finish(&mut app, json_response());
        let drawn = buffer(&mut app, 100, 26);
        assert_eq!(
            count(&drawn, is_rgb) > 0,
            rgb_expected,
            "true colour with {depth:?}"
        );
        assert_eq!(
            count(&drawn, is_indexed) > 0,
            indexed_expected,
            "palette indices with {depth:?}"
        );
    }
}

#[test]
fn tiny_and_odd_terminal_sizes_do_not_panic() {
    let dir = temp();
    let mut app = app(&dir);
    finish(&mut app, json_response());
    app.request.query.push(Pair::new("a", "1"));

    for (width, height) in [(1, 1), (4, 4), (20, 8), (39, 12), (200, 60)] {
        assert_eq!(
            rows(&buffer(&mut app, width, height)).len(),
            height as usize
        );
    }
    for mode in [Mode::History, Mode::EditUrl] {
        app.mode = mode;
        for (width, height) in [(2, 2), (30, 10), (120, 40)] {
            assert_eq!(
                rows(&buffer(&mut app, width, height)).len(),
                height as usize
            );
        }
    }
    app.mode = Mode::Normal;
    app.show_help = true;
    for (width, height) in [(2, 2), (30, 6), (120, 40)] {
        assert_eq!(
            rows(&buffer(&mut app, width, height)).len(),
            height as usize
        );
    }
}

#[test]
fn focus_moves_between_the_three_areas() {
    let dir = temp();
    let mut app = app(&dir);
    let (tx, _rx) = std::sync::mpsc::channel();
    assert_eq!(app.focus, Focus::Url);
    app.handle_key(httpview::app::Key::Tab, &tx);
    assert_eq!(app.focus, Focus::Request);
    app.handle_key(httpview::app::Key::Tab, &tx);
    assert_eq!(app.focus, Focus::Response);
    app.handle_key(httpview::app::Key::BackTab, &tx);
    assert_eq!(app.focus, Focus::Request);
}
