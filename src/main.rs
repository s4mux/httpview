//! httpview — send HTTP requests and read the answers, from the terminal.

use anyhow::{Context, Result};
use clap::{Parser, ValueEnum};
use httpview::app::{App, Key, Message, Options};
use httpview::highlight::ColorDepth;
use httpview::request::{Method, Pair, Request};
use httpview::{client, ui};
use ratatui::backend::CrosstermBackend;
use ratatui::crossterm::event::{
    self, DisableBracketedPaste, EnableBracketedPaste, Event, KeyCode, KeyEvent, KeyEventKind,
    KeyModifiers,
};
use ratatui::crossterm::execute;
use ratatui::crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use ratatui::{Terminal, TerminalOptions, Viewport};
use std::io::{self, Stdout};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

#[derive(Parser)]
#[command(
    name = "httpview",
    version = httpview::VERSION,
    about = "Send HTTP requests and read the answers, from the terminal"
)]
struct Cli {
    /// URL to start with. A bare host is treated as http://host.
    url: Option<String>,

    /// Method to start with.
    #[arg(short = 'X', long, default_value = "GET")]
    method: String,

    /// Header, repeatable: -H 'Authorization: Bearer $API_TOKEN'
    #[arg(short = 'H', long = "header", value_name = "NAME: VALUE")]
    headers: Vec<String>,

    /// JSON body, or @path to read it from a file.
    #[arg(short = 'd', long = "data", value_name = "JSON")]
    data: Option<String>,

    /// Start with auto-refresh on.
    #[arg(short = 'w', long)]
    watch: bool,

    /// Auto-refresh interval in seconds. Implies --watch.
    #[arg(long, value_name = "SECONDS")]
    interval: Option<u64>,

    /// Give up on a request after this long.
    #[arg(long, default_value_t = 30, value_name = "SECONDS")]
    timeout: u64,

    /// Where to keep the history. Overrides HTTPVIEW_HISTORY.
    #[arg(long, value_name = "PATH")]
    history: Option<PathBuf>,

    /// Show the response without syntax highlighting.
    #[arg(long)]
    no_highlight: bool,

    /// Colour scheme. Pass `list` to see the available ones.
    #[arg(long, default_value = httpview::highlight::DEFAULT_THEME)]
    theme: String,

    /// Colour depth to emit. Detection relies on COLORTERM, which some
    /// terminals do not set even when they support true colour.
    #[arg(long, value_enum, default_value_t = ColorArg::Auto)]
    color: ColorArg,
}

#[derive(Clone, Copy, ValueEnum)]
enum ColorArg {
    /// Detect from COLORTERM and TERM.
    Auto,
    #[value(name = "24bit")]
    TrueColor,
    #[value(name = "256")]
    Ansi256,
    #[value(name = "16")]
    Ansi16,
}

impl From<ColorArg> for ColorDepth {
    fn from(value: ColorArg) -> Self {
        match value {
            ColorArg::Auto => ColorDepth::detect(),
            ColorArg::TrueColor => ColorDepth::TrueColor,
            ColorArg::Ansi256 => ColorDepth::Ansi256,
            ColorArg::Ansi16 => ColorDepth::Ansi16,
        }
    }
}

/// Parses `-X get` and friends; the TUI only speaks the methods it can cycle.
fn parse_method(text: &str) -> Result<Method> {
    let wanted = text.trim().to_ascii_uppercase();
    Method::ALL
        .iter()
        .copied()
        .find(|m| m.as_str() == wanted)
        .with_context(|| {
            let known: Vec<&str> = Method::ALL.iter().map(|m| m.as_str()).collect();
            format!("unknown method {text:?} — try one of {}", known.join(", "))
        })
}

/// Splits `Name: value`, which is how curl spells a header.
fn parse_header(text: &str) -> Result<Pair> {
    let (name, value) = text
        .split_once(':')
        .with_context(|| format!("header {text:?} is not in `Name: value` form"))?;
    if name.trim().is_empty() {
        anyhow::bail!("header {text:?} has no name");
    }
    Ok(Pair::new(name.trim(), value.trim()))
}

/// Reads `-d @path` from a file, anything else literally.
fn read_data(argument: &str) -> Result<String> {
    match argument.strip_prefix('@') {
        Some(path) => std::fs::read_to_string(path)
            .with_context(|| format!("could not read the body from {path}")),
        None => Ok(argument.to_string()),
    }
}

type Backend = CrosstermBackend<Stdout>;

fn main() -> Result<()> {
    let cli = Cli::parse();

    if cli.theme == "list" {
        for name in httpview::highlight::available_themes() {
            println!("{name}");
        }
        return Ok(());
    }
    if cli.timeout == 0 {
        anyhow::bail!("--timeout must be at least 1 second");
    }

    let mut request = Request {
        method: parse_method(&cli.method)?,
        url: cli.url.unwrap_or_default(),
        ..Request::default()
    };
    // A URL given on the command line gets its parameters split out too.
    request.absorb_url_query();
    for header in &cli.headers {
        request.headers.push(parse_header(header)?);
    }
    if let Some(data) = &cli.data {
        request.body = read_data(data)?;
    }

    let has_url = !request.url.trim().is_empty();
    let options = Options {
        request,
        timeout: Duration::from_secs(cli.timeout),
        interval: Duration::from_secs(cli.interval.unwrap_or(5)),
        auto_refresh: cli.watch || cli.interval.is_some(),
        highlight: !cli.no_highlight,
        theme: cli.theme,
        depth: cli.color.into(),
        history_path: cli.history,
    };

    // Installed before the UI starts, so a TLS failure is a plain message
    // rather than a flash of alternate screen.
    client::init_tls();

    let mut app = App::new(options)?;
    let mut terminal = setup()?;
    let result = run(&mut terminal, &mut app, has_url);
    restore();
    result
}

fn setup() -> Result<Terminal<Backend>> {
    enable_raw_mode().context("could not switch the terminal to raw mode")?;
    let mut out = io::stdout();
    // Bracketed paste so a pasted URL or JSON body arrives in one piece
    // instead of as a storm of keystrokes.
    execute!(out, EnterAlternateScreen, EnableBracketedPaste)?;

    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        restore();
        previous(info);
    }));

    Ok(Terminal::with_options(
        CrosstermBackend::new(out),
        TerminalOptions {
            viewport: Viewport::Fullscreen,
        },
    )?)
}

/// Best-effort cleanup, called from the happy path and the panic hook alike.
fn restore() {
    let mut out = io::stdout();
    let _ = execute!(out, DisableBracketedPaste, LeaveAlternateScreen);
    let _ = disable_raw_mode();
}

fn run(terminal: &mut Terminal<Backend>, app: &mut App, send_immediately: bool) -> Result<()> {
    let (tx, rx): (Sender<Message>, Receiver<Message>) = mpsc::channel();

    // Given a URL on the command line, do the obvious thing.
    if send_immediately {
        app.send(&tx, true);
    }

    loop {
        terminal.draw(|frame| ui::draw(frame, app))?;

        // Short enough that the auto-refresh countdown ticks visibly.
        if event::poll(Duration::from_millis(100))? {
            match event::read()? {
                Event::Key(key) if key.kind == KeyEventKind::Press => {
                    if let Some(key) = translate(key) {
                        app.handle_key(key, &tx);
                    }
                }
                Event::Paste(text) => app.handle_key(Key::Paste(text), &tx),
                _ => {}
            }
        }

        while let Ok(message) = rx.try_recv() {
            app.handle_message(message);
        }
        app.tick(&tx);

        if app.quit {
            return Ok(());
        }
    }
}

fn translate(key: KeyEvent) -> Option<Key> {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let translated = match key.code {
        KeyCode::Char('c' | 'C') if ctrl => Key::Quit,
        KeyCode::Char('w' | 'W') if ctrl => Key::DeleteWord,
        KeyCode::Char('n' | 'N') if ctrl => Key::Down,
        KeyCode::Char('p' | 'P') if ctrl => Key::Up,
        KeyCode::Char(c) => Key::Char(c),
        KeyCode::Enter => Key::Enter,
        KeyCode::Esc => Key::Esc,
        KeyCode::Tab => Key::Tab,
        KeyCode::BackTab => Key::BackTab,
        KeyCode::Backspace => Key::Backspace,
        KeyCode::Delete => Key::Delete,
        KeyCode::Up => Key::Up,
        KeyCode::Down => Key::Down,
        KeyCode::Left => Key::Left,
        KeyCode::Right => Key::Right,
        KeyCode::PageUp => Key::PageUp,
        KeyCode::PageDown => Key::PageDown,
        KeyCode::Home => Key::Home,
        KeyCode::End => Key::End,
        _ => return None,
    };
    Some(translated)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn methods_are_accepted_in_any_case() {
        assert_eq!(parse_method("get").unwrap(), Method::Get);
        assert_eq!(parse_method(" PoSt ").unwrap(), Method::Post);
    }

    #[test]
    fn an_unknown_method_lists_the_known_ones() {
        let error = parse_method("FETCH").unwrap_err().to_string();
        assert!(error.contains("GET"), "got: {error}");
    }

    #[test]
    fn headers_are_split_on_the_first_colon() {
        let pair = parse_header("Authorization: Bearer $TOKEN").unwrap();
        assert_eq!(pair.name, "Authorization");
        assert_eq!(pair.value, "Bearer $TOKEN");
        assert!(pair.enabled);
    }

    #[test]
    fn a_header_value_may_contain_colons() {
        let pair = parse_header("X-Target: https://host:8443/x").unwrap();
        assert_eq!(pair.value, "https://host:8443/x");
    }

    #[test]
    fn a_header_without_a_colon_is_refused() {
        assert!(parse_header("nonsense").is_err());
        assert!(parse_header(": empty name").is_err());
    }

    #[test]
    fn data_is_read_from_a_file_when_prefixed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("body.json");
        std::fs::write(&path, "{\"a\":1}").unwrap();
        let text = read_data(&format!("@{}", path.display())).unwrap();
        assert_eq!(text, "{\"a\":1}");
    }

    #[test]
    fn data_without_an_at_sign_is_taken_literally() {
        assert_eq!(read_data("{\"a\":1}").unwrap(), "{\"a\":1}");
    }

    #[test]
    fn a_missing_data_file_says_which_one() {
        let error = read_data("@/definitely/not/here.json")
            .unwrap_err()
            .to_string();
        assert!(error.contains("/definitely/not/here.json"), "got: {error}");
    }
}
