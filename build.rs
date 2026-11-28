//! Records the commit the binary was built from, for `--version`.
//!
//! A release archive built from a tarball has no work tree, so the suffix is
//! empty there and `--version` prints the plain package version.

use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=.git/HEAD");
    println!("cargo:rerun-if-changed=.git/index");
    println!("cargo:rerun-if-changed=.git/refs");
    println!("cargo:rustc-env=HTTPVIEW_VERSION_SUFFIX={}", suffix());
}

fn suffix() -> String {
    let Some(commit) = git(&["rev-parse", "--short", "HEAD"]) else {
        return String::new();
    };
    // A dirty tree means the binary does not match the commit it names.
    let dirty = git(&["status", "--porcelain"])
        .map(|status| !status.is_empty())
        .unwrap_or(false);
    if dirty {
        format!(" ({commit}-dirty)")
    } else {
        format!(" ({commit})")
    }
}

fn git(args: &[&str]) -> Option<String> {
    let output = Command::new("git").args(args).output().ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).trim().to_string())
}
