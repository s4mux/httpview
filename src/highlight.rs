//! Syntax highlighting for the response body.
//!
//! Carried over from the sibling project gitview, including the lesson that
//! cost an evening there: theme colours are 24-bit and must be downsampled to
//! what the terminal can actually render. See [`ColorDepth`].
//!
//! Lines longer than [`MAX_LINE`] are passed through untouched — on minified
//! payloads the regex engine degrades by two orders of magnitude, and a 4 kB
//! line is not something anyone reads anyway.

use anyhow::{bail, Result};
use ratatui::style::Color;
use syntect::easy::HighlightLines;
use syntect::highlighting::{Theme, ThemeSet};
use syntect::parsing::{SyntaxReference, SyntaxSet};

/// Lines above this length are not highlighted.
pub const MAX_LINE: usize = 1000;

pub const DEFAULT_THEME: &str = "base16-ocean.dark";

/// How much colour the terminal can actually render.
///
/// This matters more than it looks: Apple Terminal reports
/// `TERM=xterm-256color` but cannot render 24-bit colour, and it does not
/// ignore the sequence either — it reads `ESC[48;2;22;46;30m` as separate SGR
/// parameters, so `46` becomes "background cyan". Emitting true colour there
/// paints the whole diff in a solid background instead of failing quietly.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorDepth {
    TrueColor,
    Ansi256,
    Ansi16,
}

impl ColorDepth {
    /// What the environment advertises.
    ///
    /// `COLORTERM` is the only trustworthy signal for 24-bit support; `TERM`
    /// saying `256color` says nothing about it either way.
    pub fn detect() -> Self {
        let term = std::env::var("TERM").unwrap_or_default();
        if matches!(
            std::env::var("COLORTERM").as_deref(),
            Ok("truecolor") | Ok("24bit")
        ) || term.contains("direct")
        {
            return ColorDepth::TrueColor;
        }
        if term.contains("256color") {
            return ColorDepth::Ansi256;
        }
        ColorDepth::Ansi16
    }

    /// Maps a theme colour onto something the terminal can show.
    pub fn convert(self, r: u8, g: u8, b: u8) -> Color {
        match self {
            ColorDepth::TrueColor => Color::Rgb(r, g, b),
            ColorDepth::Ansi256 => Color::Indexed(to_xterm256(r, g, b)),
            ColorDepth::Ansi16 => to_ansi16(r, g, b),
        }
    }
}

/// Channel values of the xterm 6x6x6 colour cube.
const CUBE: [u8; 6] = [0, 95, 135, 175, 215, 255];

fn distance(a: (u8, u8, u8), b: (u8, u8, u8)) -> i32 {
    let d = |x: u8, y: u8| (x as i32 - y as i32).pow(2);
    d(a.0, b.0) + d(a.1, b.1) + d(a.2, b.2)
}

/// Nearest xterm-256 palette entry, considering both the colour cube and the
/// grayscale ramp.
fn to_xterm256(r: u8, g: u8, b: u8) -> u8 {
    let level = |v: u8| -> usize {
        CUBE.iter()
            .enumerate()
            .min_by_key(|(_, &c)| (c as i32 - v as i32).abs())
            .map(|(i, _)| i)
            .unwrap_or(0)
    };
    let (ri, gi, bi) = (level(r), level(g), level(b));
    let cube = (CUBE[ri], CUBE[gi], CUBE[bi]);
    let cube_index = (16 + 36 * ri + 6 * gi + bi) as u8;

    // The ramp holds 24 greys, entry 232 + i having value 8 + 10 * i.
    let average = (r as i32 + g as i32 + b as i32) / 3;
    let gray_i = (((average - 8) as f32 / 10.0).round() as i32).clamp(0, 23);
    let gray_value = (8 + 10 * gray_i) as u8;
    let gray = (gray_value, gray_value, gray_value);

    if distance(cube, (r, g, b)) <= distance(gray, (r, g, b)) {
        cube_index
    } else {
        (232 + gray_i) as u8
    }
}

/// The 16 ANSI colours at their xterm default values.
const ANSI16: [((u8, u8, u8), Color); 16] = [
    ((0, 0, 0), Color::Black),
    ((205, 0, 0), Color::Red),
    ((0, 205, 0), Color::Green),
    ((205, 205, 0), Color::Yellow),
    ((0, 0, 238), Color::Blue),
    ((205, 0, 205), Color::Magenta),
    ((0, 205, 205), Color::Cyan),
    ((229, 229, 229), Color::Gray),
    ((127, 127, 127), Color::DarkGray),
    ((255, 0, 0), Color::LightRed),
    ((0, 255, 0), Color::LightGreen),
    ((255, 255, 0), Color::LightYellow),
    ((92, 92, 255), Color::LightBlue),
    ((255, 0, 255), Color::LightMagenta),
    ((0, 255, 255), Color::LightCyan),
    ((255, 255, 255), Color::White),
];

fn to_ansi16(r: u8, g: u8, b: u8) -> Color {
    ANSI16
        .iter()
        .min_by_key(|(rgb, _)| distance(*rgb, (r, g, b)))
        .map(|(_, color)| *color)
        .unwrap_or(Color::Reset)
}

/// One styled run of characters within a line.
#[derive(Debug, Clone)]
pub struct Fragment {
    pub color: Color,
    pub text: String,
}

pub struct Highlighter {
    syntaxes: SyntaxSet,
    theme: Theme,
    enabled: bool,
    depth: ColorDepth,
    /// `None` when the terminal has too few colours for a readable tint.
    added_background: Option<Color>,
    removed_background: Option<Color>,
}

impl Highlighter {
    pub fn new(theme_name: &str, enabled: bool, depth: ColorDepth) -> Result<Self> {
        // The "nonewlines" set is the one for lines held without their
        // trailing newline, which is how the patch is stored.
        let syntaxes = SyntaxSet::load_defaults_nonewlines();
        let mut themes = ThemeSet::load_defaults();
        let Some(theme) = themes.themes.remove(theme_name) else {
            bail!(
                "unknown theme {theme_name:?} — available: {}",
                available_themes().join(", ")
            );
        };
        let (added_background, removed_background) = tints(&theme, depth);
        Ok(Highlighter {
            syntaxes,
            theme,
            enabled,
            depth,
            added_background,
            removed_background,
        })
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    /// Flips highlighting and reports the new state.
    pub fn toggle(&mut self) -> bool {
        self.enabled = !self.enabled;
        self.enabled
    }

    pub fn depth(&self) -> ColorDepth {
        self.depth
    }

    pub fn added_background(&self) -> Option<Color> {
        self.added_background
    }

    pub fn removed_background(&self) -> Option<Color> {
        self.removed_background
    }

    /// The grammar to use for a path, or `None` when highlighting is off.
    ///
    /// Resolve this once per redraw rather than once per line. Paths with no
    /// matching grammar fall back to plain text, so the diff still gets its
    /// added and removed backgrounds.
    pub fn syntax_for(&self, path: &str) -> Option<&SyntaxReference> {
        if !self.enabled {
            return None;
        }
        let path = std::path::Path::new(path);
        let by_extension = path
            .extension()
            .and_then(|e| e.to_str())
            .and_then(|e| self.syntaxes.find_syntax_by_extension(e));
        if let Some(syntax) = by_extension {
            return Some(syntax);
        }
        // Names like `Makefile` and `Dockerfile` are registered as extensions.
        let by_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| self.syntaxes.find_syntax_by_extension(n));
        Some(by_name.unwrap_or_else(|| self.syntaxes.find_syntax_plain_text()))
    }

    /// Styled runs for one line of source.
    ///
    /// Returns `None` when the line is too long to be worth highlighting, so
    /// the caller can fall back to a single plain span.
    pub fn line(&self, syntax: &SyntaxReference, text: &str) -> Option<Vec<Fragment>> {
        if text.len() > MAX_LINE {
            return None;
        }
        let mut highlighter = HighlightLines::new(syntax, &self.theme);
        let regions = highlighter.highlight_line(text, &self.syntaxes).ok()?;
        Some(
            regions
                .into_iter()
                .map(|(style, piece)| Fragment {
                    color: self.depth.convert(
                        style.foreground.r,
                        style.foreground.g,
                        style.foreground.b,
                    ),
                    text: piece.to_string(),
                })
                .collect(),
        )
    }
}

pub fn available_themes() -> Vec<String> {
    let mut names: Vec<String> = ThemeSet::load_defaults().themes.into_keys().collect();
    names.sort();
    names
}

/// Diff backgrounds that suit the theme's own background.
///
/// With only 16 colours there is no tint subtle enough to keep code readable
/// behind it, so the diff falls back to a coloured marker column alone.
fn tints(theme: &Theme, depth: ColorDepth) -> (Option<Color>, Option<Color>) {
    if depth == ColorDepth::Ansi16 {
        return (None, None);
    }
    let dark = theme
        .settings
        .background
        .map(|bg| luminance(bg.r, bg.g, bg.b) < 0.5)
        .unwrap_or(true);
    let (added, removed) = if dark {
        ((22, 46, 30), (60, 26, 28))
    } else {
        ((214, 245, 220), (253, 220, 220))
    };
    (
        Some(depth.convert(added.0, added.1, added.2)),
        Some(depth.convert(removed.0, removed.1, removed.2)),
    )
}

fn luminance(r: u8, g: u8, b: u8) -> f32 {
    (0.2126 * r as f32 + 0.7152 * g as f32 + 0.0722 * b as f32) / 255.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn highlighter() -> Highlighter {
        Highlighter::new(DEFAULT_THEME, true, ColorDepth::TrueColor)
            .expect("default theme must load")
    }

    #[test]
    fn unknown_themes_are_rejected_with_the_alternatives() {
        // `expect_err` would need Debug on a struct holding the whole syntax set.
        let err = match Highlighter::new("no-such-theme", true, ColorDepth::TrueColor) {
            Ok(_) => panic!("a bogus theme must be rejected"),
            Err(err) => err.to_string(),
        };
        assert!(err.contains("unknown theme"));
        assert!(err.contains(DEFAULT_THEME), "the error lists real themes");
    }

    #[test]
    fn grammars_are_resolved_from_the_extension() {
        let h = highlighter();
        assert_eq!(
            h.syntax_for("src/main.rs").map(|s| s.name.as_str()),
            Some("Rust")
        );
        assert_eq!(
            h.syntax_for("a/b/thing.cpp").map(|s| s.name.as_str()),
            Some("C++")
        );
        assert_eq!(
            h.syntax_for("setup.py").map(|s| s.name.as_str()),
            Some("Python")
        );
    }

    #[test]
    fn unknown_extensions_fall_back_to_plain_text() {
        let h = highlighter();
        let syntax = h.syntax_for("data.unheardof").expect("falls back");
        assert_eq!(syntax.name, "Plain Text");
    }

    #[test]
    fn disabled_highlighting_resolves_no_grammar() {
        let h =
            Highlighter::new(DEFAULT_THEME, false, ColorDepth::TrueColor).expect("theme must load");
        assert!(h.syntax_for("src/main.rs").is_none());
    }

    #[test]
    fn a_line_is_split_into_coloured_runs_without_losing_text() {
        let h = highlighter();
        let syntax = h.syntax_for("src/main.rs").expect("rust grammar");
        let source = "let answer = 42; // a comment";
        let fragments = h.line(syntax, source).expect("short line is highlighted");

        assert!(fragments.len() > 1, "more than one colour was used");
        let rejoined: String = fragments.iter().map(|f| f.text.as_str()).collect();
        assert_eq!(rejoined, source, "every character survives");
        let distinct: std::collections::HashSet<_> =
            fragments.iter().map(|f| format!("{:?}", f.color)).collect();
        assert!(distinct.len() > 1, "keyword and comment differ in colour");
    }

    #[test]
    fn pathological_lines_are_left_alone() {
        let h = highlighter();
        let syntax = h.syntax_for("generated.cpp").expect("cpp grammar");
        let long = "x".repeat(MAX_LINE + 1);
        assert!(
            h.line(syntax, &long).is_none(),
            "a {}-char line must not be highlighted",
            long.len()
        );
        let short = "x".repeat(MAX_LINE);
        assert!(h.line(syntax, &short).is_some(), "the cap is inclusive");
    }

    #[test]
    fn tints_follow_the_theme_brightness() {
        let themes = ThemeSet::load_defaults();
        let (dark, _) = tints(&themes.themes["base16-ocean.dark"], ColorDepth::TrueColor);
        let (light, _) = tints(&themes.themes["InspiredGitHub"], ColorDepth::TrueColor);
        assert_ne!(dark, light, "light themes get light tints");
    }

    #[test]
    fn sixteen_colour_terminals_get_no_tint() {
        let themes = ThemeSet::load_defaults();
        let (added, removed) = tints(&themes.themes["base16-ocean.dark"], ColorDepth::Ansi16);
        assert_eq!(added, None, "no tint is readable with 16 colours");
        assert_eq!(removed, None);
    }

    #[test]
    fn true_colour_passes_through_unchanged() {
        assert_eq!(
            ColorDepth::TrueColor.convert(12, 34, 56),
            Color::Rgb(12, 34, 56)
        );
    }

    #[test]
    fn the_256_palette_hits_the_known_anchors() {
        // Cube corners and the exact cube levels must map onto themselves.
        assert_eq!(ColorDepth::Ansi256.convert(0, 0, 0), Color::Indexed(16));
        assert_eq!(
            ColorDepth::Ansi256.convert(255, 255, 255),
            Color::Indexed(231)
        );
        assert_eq!(ColorDepth::Ansi256.convert(255, 0, 0), Color::Indexed(196));
        assert_eq!(ColorDepth::Ansi256.convert(0, 255, 0), Color::Indexed(46));
        assert_eq!(ColorDepth::Ansi256.convert(0, 0, 255), Color::Indexed(21));
    }

    #[test]
    fn near_greys_prefer_the_grayscale_ramp() {
        // 0x58 is 88: closer to ramp entry 88 (232 + 8) than to any cube level.
        let Color::Indexed(index) = ColorDepth::Ansi256.convert(88, 88, 88) else {
            panic!("256-colour conversion must produce a palette index");
        };
        assert!(
            (232..=255).contains(&index),
            "expected a grayscale entry, got {index}"
        );
    }

    #[test]
    fn the_256_palette_never_leaves_the_valid_range() {
        for r in (0..=255u8).step_by(17) {
            for g in (0..=255u8).step_by(17) {
                for b in (0..=255u8).step_by(17) {
                    let Color::Indexed(index) = ColorDepth::Ansi256.convert(r, g, b) else {
                        panic!("must be a palette index");
                    };
                    assert!(index >= 16, "system colours are never chosen: {index}");
                }
            }
        }
    }

    #[test]
    fn sixteen_colours_pick_the_nearest_name() {
        assert_eq!(ColorDepth::Ansi16.convert(250, 10, 10), Color::LightRed);
        assert_eq!(ColorDepth::Ansi16.convert(10, 200, 10), Color::Green);
        assert_eq!(ColorDepth::Ansi16.convert(0, 0, 0), Color::Black);
        assert_eq!(ColorDepth::Ansi16.convert(250, 250, 250), Color::White);
    }

    #[test]
    fn toggling_turns_highlighting_off_and_on() {
        let mut h = highlighter();
        assert!(h.enabled());
        assert!(!h.toggle());
        assert!(h.syntax_for("src/main.rs").is_none());
        assert!(h.toggle());
        assert!(h.syntax_for("src/main.rs").is_some());
    }
}
