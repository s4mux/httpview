//! Drawing. All layout lives here; `App` only holds state.

use ratatui::layout::{Constraint, Layout, Position, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph};
use ratatui::Frame;
use unicode_width::UnicodeWidthStr;

use crate::app::{App, Focus, Mode, PairCell, RequestTab, ResponseTab, StatusKind};
use crate::fuzzy::Match;
use crate::request::{self, Pair};
use crate::response::StatusClass;

fn focused_border(focused: bool) -> Style {
    if focused {
        Style::default().fg(Color::Cyan)
    } else {
        Style::default().fg(Color::DarkGray)
    }
}

fn method_style(method: crate::request::Method) -> Style {
    use crate::request::Method::*;
    let colour = match method {
        Get => Color::Green,
        Post => Color::Yellow,
        Put | Patch => Color::Blue,
        Delete => Color::Red,
        Head | Options => Color::Magenta,
    };
    Style::default()
        .fg(Color::Black)
        .bg(colour)
        .add_modifier(Modifier::BOLD)
}

fn status_style(class: StatusClass) -> Style {
    let colour = match class {
        StatusClass::Success => Color::Green,
        StatusClass::Redirect => Color::Cyan,
        StatusClass::ClientError => Color::Yellow,
        StatusClass::ServerError => Color::Red,
        StatusClass::Informational | StatusClass::Unknown => Color::Magenta,
    };
    Style::default().fg(colour).add_modifier(Modifier::BOLD)
}

/// Truncates to `width` display columns, appending an ellipsis when cut.
fn fit(text: &str, width: usize) -> String {
    if width == 0 {
        return String::new();
    }
    if text.width() <= width {
        return text.to_string();
    }
    let mut out = String::new();
    let mut used = 0;
    for ch in text.chars() {
        let w = ch.to_string().width().max(1);
        if used + w > width.saturating_sub(1) {
            break;
        }
        out.push(ch);
        used += w;
    }
    out.push('\u{2026}');
    out
}

fn pad_to(text: &str, width: usize) -> String {
    let w = text.width();
    if w >= width {
        text.to_string()
    } else {
        format!("{}{}", text, " ".repeat(width - w))
    }
}

pub fn draw(frame: &mut Frame, app: &mut App) {
    let chunks = Layout::vertical([
        Constraint::Length(1),
        Constraint::Percentage(45),
        Constraint::Fill(1),
        Constraint::Length(1),
    ])
    .split(frame.area());

    draw_title(frame, chunks[0], app);
    draw_request(frame, chunks[1], app);
    draw_response(frame, chunks[2], app);
    draw_status(frame, chunks[3], app);

    if app.mode == Mode::History {
        draw_history(frame, frame.area(), app);
    }
    if app.show_help {
        draw_help(frame, frame.area());
    }
}

fn draw_title(frame: &mut Frame, area: Rect, app: &App) {
    let mut spans = vec![
        Span::styled(
            " httpview ",
            Style::default()
                .fg(Color::Black)
                .bg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw(" "),
    ];

    if app.in_flight {
        spans.push(Span::styled(
            "sending\u{2026}",
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        ));
    } else if let Some(remaining) = app.next_refresh_in() {
        spans.push(Span::styled(
            format!(
                "auto-refresh {}s \u{b7} next in {}s",
                app.interval.as_secs(),
                remaining.as_secs()
            ),
            Style::default().fg(Color::Cyan),
        ));
    } else if app.auto_refresh {
        spans.push(Span::styled(
            format!("auto-refresh {}s", app.interval.as_secs()),
            Style::default().fg(Color::Cyan),
        ));
    }

    // A literal token in an auth header would be written to the history file.
    if app.leaks_a_secret() {
        spans.push(Span::styled(
            "   literal secret in a header \u{2014} use $VAR",
            Style::default()
                .fg(Color::Black)
                .bg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        ));
    }

    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn draw_request(frame: &mut Frame, area: Rect, app: &mut App) {
    let focused = app.focus == Focus::Url || app.focus == Focus::Request;
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(focused_border(focused))
        .title(Span::styled(
            " Request ",
            Style::default().add_modifier(Modifier::BOLD),
        ));
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let rows = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Fill(1),
    ])
    .split(inner);

    draw_url(frame, rows[0], app);
    draw_tabs(frame, rows[1], app);
    match app.request_tab {
        RequestTab::Body => draw_body(frame, rows[2], app),
        _ => draw_pairs(frame, rows[2], app),
    }

    // The completion list hangs below the URL, over whatever is beneath it.
    if app.mode == Mode::EditUrl && !app.completion.is_empty() {
        draw_completion(frame, rows[0], inner, app);
    }
}

fn draw_url(frame: &mut Frame, area: Rect, app: &App) {
    let method = app.method();
    let chip = format!(" {} ", method.as_str());
    let chip_width = chip.width();
    let editing = app.mode == Mode::EditUrl;

    let available = (area.width as usize).saturating_sub(chip_width + 1);
    let (text, cursor_column) = if editing {
        app.url_input.view(available)
    } else {
        let shown = app.request.url.clone();
        (fit(&shown, available), 0)
    };

    let url_style = if app.request.url.trim().is_empty() && !editing {
        Style::default().fg(Color::DarkGray)
    } else {
        Style::default()
    };
    let shown = if text.is_empty() && !editing {
        "press u to type a URL".to_string()
    } else {
        text
    };

    let line = Line::from(vec![
        Span::styled(chip, method_style(method)),
        Span::raw(" "),
        Span::styled(shown, url_style),
    ]);
    frame.render_widget(Paragraph::new(line), area);

    if editing {
        let x = area.x + chip_width as u16 + 1 + cursor_column as u16;
        frame.set_cursor_position(Position::new(x.min(area.x + area.width - 1), area.y));
    }
}

fn draw_tabs(frame: &mut Frame, area: Rect, app: &App) {
    let body_marker = if app.request.body.trim().is_empty() {
        String::new()
    } else {
        " \u{25cf}".to_string()
    };
    let labels = [
        (
            RequestTab::Query,
            format!("1 Query ({})", app.request.query.len()),
        ),
        (
            RequestTab::Headers,
            format!("2 Headers ({})", app.request.headers.len()),
        ),
        (RequestTab::Body, format!("3 Body{body_marker}")),
    ];

    let mut spans = Vec::new();
    for (tab, label) in labels {
        let active = app.request_tab == tab;
        // A body on a GET is ignored, so say so rather than letting it look live.
        let dim = tab == RequestTab::Body && !app.method().takes_body();
        let style = if active {
            Style::default()
                .fg(Color::Black)
                .bg(Color::Cyan)
                .add_modifier(Modifier::BOLD)
        } else if dim {
            Style::default().fg(Color::DarkGray)
        } else {
            Style::default().fg(Color::Gray)
        };
        spans.push(Span::styled(format!(" {label} "), style));
        spans.push(Span::raw(" "));
    }
    if app.request_tab == RequestTab::Body && !app.method().takes_body() {
        spans.push(Span::styled(
            format!("not sent with {}", app.method().as_str()),
            Style::default().fg(Color::DarkGray),
        ));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn draw_pairs(frame: &mut Frame, area: Rect, app: &mut App) {
    let rows: &Vec<Pair> = match app.request_tab {
        RequestTab::Headers => &app.request.headers,
        _ => &app.request.query,
    };
    if rows.is_empty() {
        let hint = match app.request_tab {
            RequestTab::Headers => " no headers \u{2014} press a to add one",
            _ => " no query parameters \u{2014} press a to add one, or paste a URL with ?a=1",
        };
        frame.render_widget(
            Paragraph::new(hint).style(Style::default().fg(Color::DarkGray)),
            area,
        );
        return;
    }

    let width = area.width as usize;
    let name_width = (width / 3).clamp(8, 32);
    let selected = app.selected_row();
    let focused = app.focus == Focus::Request;
    let editing = app.mode == Mode::EditPair;

    let mut lines: Vec<Line> = Vec::new();
    let height = area.height as usize;
    let first = selected.saturating_sub(height.saturating_sub(1));

    for (index, pair) in rows.iter().enumerate().skip(first).take(height) {
        let is_selected = index == selected;
        let mark = if pair.enabled { "\u{2713}" } else { "\u{00b7}" };
        let mark_style = if pair.enabled {
            Style::default().fg(Color::Green)
        } else {
            Style::default().fg(Color::DarkGray)
        };

        let editing_this = editing && is_selected;
        let name_text = if editing_this && app.pair_cell == PairCell::Name {
            app.pair_input.view(name_width).0
        } else {
            fit(&pair.name, name_width)
        };
        let value_room = width.saturating_sub(name_width + 6);
        let value_text = if editing_this && app.pair_cell == PairCell::Value {
            app.pair_input.view(value_room).0
        } else {
            fit(&pair.value, value_room)
        };

        // A placeholder is safe to show; a literal secret is flagged.
        let risky = app.request_tab == RequestTab::Headers
            && request::is_sensitive_header(&pair.name)
            && !pair.value.trim().is_empty()
            && !request::is_placeholder(&pair.value);
        let value_style = if risky {
            Style::default().fg(Color::Yellow)
        } else if request::is_placeholder(&pair.value) {
            Style::default().fg(Color::Cyan)
        } else {
            Style::default()
        };

        let mut spans = vec![
            Span::styled(format!(" {mark} "), mark_style),
            Span::styled(
                pad_to(&name_text, name_width),
                if pair.enabled {
                    Style::default().add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(Color::DarkGray)
                },
            ),
            Span::styled(" = ", Style::default().fg(Color::DarkGray)),
            Span::styled(value_text, value_style),
        ];
        if risky {
            spans.push(Span::styled(
                "  \u{26a0}",
                Style::default().fg(Color::Yellow),
            ));
        }

        let mut line = Line::from(spans);
        if is_selected {
            line = line.style(
                Style::default()
                    .bg(if focused {
                        Color::DarkGray
                    } else {
                        Color::Black
                    })
                    .add_modifier(Modifier::BOLD),
            );
        }
        lines.push(line);
    }

    frame.render_widget(Paragraph::new(lines), area);

    if editing {
        // Put the terminal cursor where the text is being typed.
        let row = selected.saturating_sub(first) as u16;
        let column = match app.pair_cell {
            PairCell::Name => 3 + app.pair_input.view(name_width).1,
            PairCell::Value => {
                3 + name_width + 3 + app.pair_input.view(width.saturating_sub(name_width + 6)).1
            }
        };
        let x = area.x + (column as u16).min(area.width.saturating_sub(1));
        frame.set_cursor_position(Position::new(
            x,
            area.y + row.min(area.height.saturating_sub(1)),
        ));
    }
}

fn draw_body(frame: &mut Frame, area: Rect, app: &mut App) {
    let editing = app.mode == Mode::EditBody;
    if app.body.is_empty() && !editing {
        frame.render_widget(
            Paragraph::new(" no body \u{2014} press i to type JSON, f to format it")
                .style(Style::default().fg(Color::DarkGray)),
            area,
        );
        return;
    }

    let height = area.height as usize;
    let (row, column) = app.body.cursor();
    let first = row.saturating_sub(height.saturating_sub(1));
    let syntax = app.highlighter.syntax_for("body.json");

    let lines: Vec<Line> = app
        .body
        .lines()
        .iter()
        .skip(first)
        .take(height)
        .map(|text| highlighted_line(text, syntax, &app.highlighter, area.width as usize))
        .collect();
    frame.render_widget(Paragraph::new(lines), area);

    if editing {
        let x = area.x + (column as u16).min(area.width.saturating_sub(1));
        let y = area.y + ((row - first) as u16).min(area.height.saturating_sub(1));
        frame.set_cursor_position(Position::new(x, y));
    }
}

/// One line of source, syntax coloured when highlighting is on.
fn highlighted_line(
    text: &str,
    syntax: Option<&syntect::parsing::SyntaxReference>,
    highlighter: &crate::highlight::Highlighter,
    width: usize,
) -> Line<'static> {
    let Some(syntax) = syntax else {
        return Line::from(Span::raw(fit(text, width)));
    };
    match highlighter.line(syntax, text) {
        Some(fragments) => {
            let mut spans = Vec::new();
            let mut used = 0;
            for fragment in fragments {
                if used >= width {
                    break;
                }
                let room = width - used;
                let piece = fit(&fragment.text, room);
                used += piece.width();
                spans.push(Span::styled(piece, Style::default().fg(fragment.color)));
            }
            Line::from(spans)
        }
        None => Line::from(Span::raw(fit(text, width))),
    }
}

fn draw_completion(frame: &mut Frame, url_row: Rect, bounds: Rect, app: &App) {
    let rows = app
        .completion
        .len()
        .min(bounds.height.saturating_sub(1) as usize);
    if rows == 0 {
        return;
    }
    let area = Rect {
        x: bounds.x,
        y: url_row.y + 1,
        width: bounds.width,
        height: (rows as u16 + 2).min(bounds.height.saturating_sub(1)),
    };
    frame.render_widget(Clear, area);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::Cyan))
        .title(Span::styled(
            " from history \u{2014} Tab to accept ",
            Style::default().fg(Color::Cyan),
        ));
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let labels = app.history.labels();
    let lines: Vec<Line> = app
        .completion
        .iter()
        .take(inner.height as usize)
        .enumerate()
        .map(|(row, found)| {
            let label = labels.get(found.index).cloned().unwrap_or_default();
            let mut line = match_line(&label, found, inner.width as usize);
            if row == app.completion_selected {
                line = line.style(Style::default().bg(Color::DarkGray));
            }
            line
        })
        .collect();
    frame.render_widget(Paragraph::new(lines), inner);
}

/// Renders a candidate with the fuzzy-matched characters emphasised.
fn match_line(label: &str, found: &Match, width: usize) -> Line<'static> {
    let shown = fit(label, width);
    let mut spans = Vec::new();
    let mut buffer = String::new();
    let mut buffer_matched = false;

    for (index, ch) in shown.chars().enumerate() {
        let matched = found.positions.contains(&(index as u32));
        if matched != buffer_matched && !buffer.is_empty() {
            spans.push(styled_run(&buffer, buffer_matched));
            buffer.clear();
        }
        buffer_matched = matched;
        buffer.push(ch);
    }
    if !buffer.is_empty() {
        spans.push(styled_run(&buffer, buffer_matched));
    }
    Line::from(spans)
}

fn styled_run(text: &str, matched: bool) -> Span<'static> {
    let style = if matched {
        Style::default()
            .fg(Color::Cyan)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default()
    };
    Span::styled(text.to_string(), style)
}

fn draw_response(frame: &mut Frame, area: Rect, app: &mut App) {
    let focused = app.focus == Focus::Response;
    let tab = match app.response_tab {
        ResponseTab::Body => "Body",
        ResponseTab::Headers => "Headers",
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(focused_border(focused))
        .title(Span::styled(
            format!(" Response \u{b7} {tab} (v) "),
            Style::default().add_modifier(Modifier::BOLD),
        ));
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let rows = Layout::vertical([Constraint::Length(1), Constraint::Fill(1)]).split(inner);
    draw_response_summary(frame, rows[0], app);
    // One column of inset, so the body does not touch the border.
    let content = Rect {
        x: rows[1].x + 1,
        width: rows[1].width.saturating_sub(1),
        ..rows[1]
    };
    app.response_rows_visible = content.height as usize;

    let Some(response) = &app.response else {
        let hint = match &app.error {
            Some(problem) => format!(" {problem}"),
            None => " press Enter to send".to_string(),
        };
        let style = if app.error.is_some() {
            Style::default().fg(Color::Red)
        } else {
            Style::default().fg(Color::DarkGray)
        };
        frame.render_widget(Paragraph::new(hint).style(style), content);
        return;
    };

    let width = content.width as usize;
    let height = content.height as usize;
    let lines: Vec<Line> = match app.response_tab {
        ResponseTab::Headers => response
            .headers
            .iter()
            .skip(app.response_scroll)
            .take(height)
            .map(|(name, value)| {
                let name_width = 28usize.min(width / 2);
                Line::from(vec![
                    Span::styled(
                        pad_to(&fit(name, name_width), name_width),
                        Style::default().fg(Color::Cyan),
                    ),
                    Span::raw(" "),
                    Span::raw(fit(value, width.saturating_sub(name_width + 1))),
                ])
            })
            .collect(),
        ResponseTab::Body => {
            let name = format!("response.{}", response.suggested_extension());
            let syntax = app.highlighter.syntax_for(&name);
            response
                .display_body()
                .lines()
                .skip(app.response_scroll)
                .take(height)
                .map(|text| highlighted_line(text, syntax, &app.highlighter, width))
                .collect()
        }
    };
    frame.render_widget(Paragraph::new(lines), content);
}

fn draw_response_summary(frame: &mut Frame, area: Rect, app: &App) {
    let Some(response) = &app.response else {
        frame.render_widget(
            Paragraph::new(" no response yet").style(Style::default().fg(Color::DarkGray)),
            area,
        );
        return;
    };

    let dim = Style::default().fg(Color::DarkGray);
    let mut spans = vec![
        Span::raw(" "),
        Span::styled(
            format!("{} {}", response.status, response.status_text),
            status_style(response.status_class()),
        ),
        Span::styled("  \u{b7}  ", dim),
        Span::styled(
            response.duration_label(),
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled("  \u{b7}  ", dim),
        Span::raw(response.size_label()),
    ];
    if let Some(kind) = response.content_type() {
        spans.push(Span::styled("  \u{b7}  ", dim));
        spans.push(Span::styled(fit(kind, 40), dim));
    }
    let total = app.response_line_count();
    if total > 0 {
        spans.push(Span::styled(
            format!("  \u{b7}  line {} of {}", app.response_scroll + 1, total),
            dim,
        ));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn draw_history(frame: &mut Frame, area: Rect, app: &App) {
    let width = area.width.saturating_sub(8).min(110);
    let height = area.height.saturating_sub(6);
    let popup = Rect {
        x: area.x + (area.width.saturating_sub(width)) / 2,
        y: area.y + (area.height.saturating_sub(height)) / 2,
        width,
        height,
    };
    frame.render_widget(Clear, popup);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::Cyan))
        .title(Span::styled(
            format!(" History ({}) ", app.history.entries().len()),
            Style::default().add_modifier(Modifier::BOLD),
        ));
    let inner = block.inner(popup);
    frame.render_widget(block, popup);

    let rows = Layout::vertical([Constraint::Length(2), Constraint::Fill(1)]).split(inner);
    let filter = app.history_filter.text();
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled("search ", Style::default().fg(Color::DarkGray)),
            Span::raw(filter.clone()),
            Span::styled("\u{2588}", Style::default().fg(Color::Cyan)),
        ])),
        rows[0],
    );

    if app.history.is_empty() {
        frame.render_widget(
            Paragraph::new(" nothing here yet \u{2014} send a request and it will show up")
                .style(Style::default().fg(Color::DarkGray)),
            rows[1],
        );
        return;
    }

    let height = rows[1].height as usize;
    let first = app
        .history_selected
        .saturating_sub(height.saturating_sub(1));
    let labels = app.history.labels();
    let entries = app.history.entries();

    let mut lines: Vec<Line> = Vec::new();
    for (row, found) in app
        .history_matches
        .iter()
        .enumerate()
        .skip(first)
        .take(height)
    {
        let label = labels.get(found.index).cloned().unwrap_or_default();
        let entry = &entries[found.index];
        let suffix = match (entry.last_status, entry.last_duration_ms) {
            (Some(status), Some(ms)) => {
                format!("  {status} \u{b7} {ms} ms \u{b7} {}\u{00d7}", entry.count)
            }
            (Some(status), None) => format!("  {status} \u{b7} {}\u{00d7}", entry.count),
            _ => format!("  failed \u{b7} {}\u{00d7}", entry.count),
        };
        let room = (rows[1].width as usize).saturating_sub(suffix.width() + 1);
        let mut line = match_line(&label, found, room);
        line.spans
            .push(Span::styled(suffix, Style::default().fg(Color::DarkGray)));
        if row == app.history_selected {
            line = line.style(Style::default().bg(Color::DarkGray));
        }
        lines.push(line);
    }
    if lines.is_empty() {
        lines.push(Line::from(Span::styled(
            " no match",
            Style::default().fg(Color::DarkGray),
        )));
    }
    frame.render_widget(Paragraph::new(lines), rows[1]);
}

fn draw_status(frame: &mut Frame, area: Rect, app: &App) {
    let hints = match app.mode {
        Mode::EditUrl => " type a URL   Tab accept completion   Enter send   Esc cancel",
        Mode::EditPair => " Tab switch name and value   Enter confirm   Esc cancel",
        Mode::EditBody => " Enter newline   Tab two spaces   Esc leave editing",
        Mode::History => " type to filter   Enter re-run   Tab load only   Esc close",
        Mode::Normal => {
            " Enter send   u URL   m method   1/2/3 tabs   a add   i edit   / history   r refresh   ? help   q quit"
        }
    };

    let left = if app.status.is_visible() {
        let style = match app.status.kind {
            StatusKind::Info => Style::default().fg(Color::Cyan),
            StatusKind::Error => Style::default().fg(Color::Red),
        };
        Span::styled(format!(" {}", app.status.text), style)
    } else {
        Span::styled(hints, Style::default().fg(Color::DarkGray))
    };

    let right = format!("{} ", app.history.entries().len());
    let right = format!("history: {right}");
    let total = area.width as usize;
    let gap = total
        .saturating_sub(left.content.width() + right.width())
        .max(1);
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            left,
            Span::raw(" ".repeat(gap)),
            Span::styled(right, Style::default().fg(Color::DarkGray)),
        ])),
        area,
    );
}

fn draw_help(frame: &mut Frame, area: Rect) {
    let entries: &[(&str, &str)] = &[
        ("Enter", "send the request"),
        ("u", "edit the URL, with completion from history"),
        ("m / M", "next / previous method"),
        ("1 / 2 / 3", "query, headers, body"),
        ("Tab / Shift-Tab", "move between URL, request, response"),
        ("a / d / x", "add row, delete row, enable or disable row"),
        ("i / I", "edit the value / the name, or the body"),
        ("f", "format the JSON body"),
        ("v", "switch the response between body and headers"),
        ("j / k, arrows", "move or scroll"),
        ("g / G", "jump to the top / bottom"),
        ("/", "history: Enter re-runs, Tab loads only"),
        ("r", "toggle auto-refresh"),
        ("+ / -", "longer / shorter interval"),
        ("y", "copy the response body"),
        ("H", "toggle syntax highlighting"),
        ("q / Ctrl-c", "quit"),
        ("", ""),
        (
            "$VAR in a value",
            "substituted from the environment on send,",
        ),
        ("", "so the history file keeps the placeholder"),
    ];

    let width = 66u16.min(area.width.saturating_sub(4));
    let height = (entries.len() as u16 + 2).min(area.height.saturating_sub(2));
    let popup = Rect {
        x: area.x + (area.width.saturating_sub(width)) / 2,
        y: area.y + (area.height.saturating_sub(height)) / 2,
        width,
        height,
    };
    frame.render_widget(Clear, popup);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::Cyan))
        .title(Span::styled(
            " Keys ",
            Style::default().add_modifier(Modifier::BOLD),
        ));
    let inner = block.inner(popup);
    frame.render_widget(block, popup);

    let lines: Vec<Line> = entries
        .iter()
        .map(|(keys, what)| {
            Line::from(vec![
                Span::styled(
                    pad_to(keys, 18),
                    Style::default()
                        .fg(Color::Yellow)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::raw(*what),
            ])
        })
        .collect();
    frame.render_widget(Paragraph::new(lines), inner);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_truncates_with_an_ellipsis() {
        assert_eq!(fit("abcdefgh", 4), "abc\u{2026}");
        assert_eq!(fit("abc", 10), "abc");
        assert_eq!(fit("abc", 0), "");
    }

    #[test]
    fn pad_to_fills_but_never_cuts() {
        assert_eq!(pad_to("ab", 4), "ab  ");
        assert_eq!(pad_to("abcd", 2), "abcd");
    }

    #[test]
    fn matched_runs_are_split_from_unmatched_ones() {
        let found = Match {
            index: 0,
            score: 1,
            positions: vec![0, 1],
        };
        let line = match_line("abcd", &found, 10);
        assert_eq!(line.spans.len(), 2, "one matched run, one plain");
        assert_eq!(line.spans[0].content, "ab");
        assert_eq!(line.spans[1].content, "cd");
    }

    #[test]
    fn a_label_with_no_matches_is_one_plain_run() {
        let found = Match {
            index: 0,
            score: 0,
            positions: Vec::new(),
        };
        let line = match_line("abcd", &found, 10);
        assert_eq!(line.spans.len(), 1);
    }
}
