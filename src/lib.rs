//! httpview — send HTTP requests and read the answers, from the terminal.

/// What `--version` prints: the package version plus the commit it was built
/// from, when that is knowable.
pub const VERSION: &str = concat!(env!("CARGO_PKG_VERSION"), env!("HTTPVIEW_VERSION_SUFFIX"));

pub mod app;
pub mod client;
pub mod clipboard;
pub mod fuzzy;
pub mod highlight;
pub mod history;
pub mod input;
pub mod request;
pub mod response;
pub mod ui;
