//! Copying to the system clipboard by shelling out.
//!
//! Avoids a clipboard crate, which on Linux means pulling in X11 or Wayland
//! bindings; the command line tools are already there when they are needed.

use anyhow::{bail, Result};
use std::io::Write;
use std::process::{Command, Stdio};

/// Copies `text`, returning the tool that accepted it.
pub fn copy(text: &str) -> Result<&'static str> {
    let candidates: &[(&str, &[&str])] = &[
        ("pbcopy", &[]),
        ("wl-copy", &[]),
        ("xclip", &["-selection", "clipboard"]),
        ("xsel", &["--clipboard", "--input"]),
        ("clip", &[]),
    ];
    for (program, args) in candidates {
        let child = Command::new(program)
            .args(*args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        let Ok(mut child) = child else { continue };
        if let Some(stdin) = child.stdin.as_mut() {
            let _ = stdin.write_all(text.as_bytes());
        }
        if child.wait().map(|s| s.success()).unwrap_or(false) {
            return Ok(program);
        }
    }
    bail!("no clipboard tool found (tried pbcopy, wl-copy, xclip, xsel, clip)")
}
