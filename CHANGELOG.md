# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.0.1] - 2026-11-29

First release. A stripped-down curl with a terminal interface.

### Added

- Pick a method, type a URL, press Enter. A bare host is treated as
  `http://host`
- Query parameters and headers as editable rows that can be enabled and
  disabled individually. A URL pasted with `?page=2&per_page=50` is split into
  rows and percent-decoded
- JSON body editor for POST, PUT and PATCH, with `f` to format it. A body on a
  method that does not send one is marked as such rather than quietly ignored
- Responses pretty-printed and syntax highlighted, preserving the server's key
  order rather than sorting alphabetically
- Status, elapsed time, size and content type on one line; `v` switches between
  the body and the response headers
- Local history as JSON Lines. Repeating a call folds into one entry with a
  counter, the newest 500 are kept, and the file is written through a temporary
  rename so an interrupted save cannot truncate it
- Fuzzy search over the history with `/`: `Enter` re-runs an entry, `Tab` loads
  it without sending. The same ranking drives the completion offered while
  typing a URL, where `Tab` accepts the whole stored request
- Auto-refresh on an interval with `r`, adjustable with `+` and `-`.
  Deliberately not recorded in the history, so a watch left running cannot
  drown out what you actually did
- Environment variable references `$NAME` and `${NAME}` in any value,
  substituted on send; `$$` is a literal dollar. The history keeps the
  placeholder, so it holds no secrets. An unset variable is refused by name
  rather than sent literally
- A literal value in an `Authorization`, `Cookie`, `X-Api-Key` or
  `Proxy-Authorization` header is flagged, since that value would be written to
  the history
- curl-shaped flags: `-X`, `-H`, `-d` including `-d @file`, plus `--watch`,
  `--interval`, `--timeout` and `--history`
- `y` copies the response body via pbcopy, wl-copy, xclip, xsel or clip
- Colour depth detection, so terminals that cannot render 24-bit colour get the
  nearest palette entry instead. `--color` overrides it
- `--version` names the commit the binary was built from, and marks it `-dirty`
  when the work tree had uncommitted changes

### Notes

- TLS uses rustls with the `ring` provider rather than the default
  `aws-lc-rs`, which needs cmake and makes cross-compiling to arm64 and musl
  painful
- The end-to-end tests run against a throwaway server inside the test process,
  so nothing in the suite leaves the machine

[Unreleased]: https://github.com/s4mux/httpview/compare/v0.0.1...HEAD
[0.0.1]: https://github.com/s4mux/httpview/releases/tag/v0.0.1
