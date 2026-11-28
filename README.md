# httpview

[![CI](https://github.com/s4mux/httpview/actions/workflows/ci.yml/badge.svg)](https://github.com/s4mux/httpview/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-yellow.svg)](LICENSE)

Send an HTTP request, read the answer. A stripped-down curl with a terminal
interface, for the handful of things a graphical API client gets opened for.

```
 httpview
┌ Request ───────────────────────────────────────────────────────────────────────────┐
│ GET  http://127.0.0.1:8731/v1/status                                               │
│ 1 Query (2)   2 Headers (1)   3 Body                                               │
│ ✓ verbose                      = true                                              │
│ ✓ limit                        = 20                                                │
│                                                                                    │
│                                                                                    │
│                                                                                    │
│                                                                                    │
│                                                                                    │
└────────────────────────────────────────────────────────────────────────────────────┘
┌ Response · Body (v) ───────────────────────────────────────────────────────────────┐
│ 200 OK  ·  3 ms  ·  166 B  ·  application/json  ·  line 1 of 15                    │
│ {                                                                                  │
│   "service": "demo",                                                               │
│   "version": "1.4.2",                                                              │
│   "uptime_s": 98213,                                                               │
│   "endpoints": [                                                                   │
│     "/health",                                                                     │
│     "/v1/users",                                                                   │
│     "/v1/orders"                                                                   │
└────────────────────────────────────────────────────────────────────────────────────┘
 Enter send   u URL   m method   1/2/3 tabs   a add   i edit   / history   r refresh
```

Pick a method, type a URL, send it, read formatted JSON — and see how long it
took. Query parameters are editable rows rather than a string you have to get
right by hand. Every request lands in a local history you can fuzzy-search and
re-run, and a request can refresh itself on an interval.

## Scope

Deliberately small. There are no collections, no environments, no test
scripting, no code generation. If you want those, [slumber] and [atac] are
both good and both more thorough.

What this does that they do not: you type a URL straight in rather than
writing a collection file first, and a request can repeat itself on an
interval.

[slumber]: https://github.com/LucasPickering/slumber
[atac]: https://github.com/Julien-cpsn/ATAC

## Install

**Pre-built binary** (no Rust toolchain needed):

Download the archive for your platform from the
[Releases page](https://github.com/s4mux/httpview/releases), extract it, and
move the binary onto your `$PATH`:

```sh
# Linux / macOS
tar -xzf httpview_<version>_<platform>.tar.gz
mv httpview_<version>_<platform>/httpview ~/.local/bin/

# Windows — extract the .zip and move httpview.exe to a directory in %PATH%
```

Archives are published for Linux (x86-64 glibc, x86-64 static, arm64), macOS
(Intel and Apple silicon) and Windows (x86-64), with a `SHA256SUMS` file.

The macOS binaries are not signed or notarised, so Gatekeeper quarantines them
on download. Clear the flag once:

```sh
xattr -d com.apple.quarantine httpview
```

**From source** (requires Rust 1.88 or newer):

```sh
cargo build --release
cp target/release/httpview ~/.local/bin/
```

A binary built from a work tree names the commit it came from, so a self-built
one is always identifiable:

```sh
$ httpview --version
httpview 0.0.1 (a1b2c3d)        # or 0.0.1 (a1b2c3d-dirty)
```

## Use

Start empty and type, or hand it a request on the command line — the flags are
curl's, so an invocation you already have mostly works:

```sh
httpview                                      # start empty
httpview https://api.example.com/v1/users     # sends straight away
httpview api.example.com/health               # a bare host means http://
httpview -X POST -d '{"name": "ada"}' https://api.example.com/v1/users
httpview -H 'Authorization: Bearer $API_TOKEN' https://api.example.com/me
httpview -d @body.json -X PUT https://api.example.com/v1/users/1
httpview --watch --interval 10 https://api.example.com/health
```

A URL with a query string is split into editable rows, so
`?page=2&per_page=50` arrives as two rows you can toggle rather than text you
have to re-type.

### Keys

| Key | What it does |
| --- | --- |
| `Enter` | send the request |
| `u` | edit the URL, with fuzzy completion from history |
| `m` / `M` | next / previous method |
| `1` / `2` / `3` | query, headers, body |
| `Tab` / `Shift-Tab` | move between URL, request and response |
| `a` / `d` / `x` | add a row, delete it, enable or disable it |
| `i` / `I` | edit the value / the name, or the body |
| `f` | format the JSON body |
| `v` | switch the response between body and headers |
| `j` / `k`, arrows | move or scroll |
| `g` / `G` | jump to the top / bottom |
| `/` | history: `Enter` re-runs, `Tab` loads without sending |
| `r` | toggle auto-refresh |
| `+` / `-` | longer / shorter interval |
| `y` | copy the response body to the clipboard |
| `H` | toggle syntax highlighting |
| `?` | key help |
| `q`, `Ctrl-c` | quit |

`Ctrl-w` deletes a word while editing, which is the quick way to back out of a
URL path segment by segment.

## Secrets

Any value — URL, parameter, header, body — may reference an environment
variable as `$NAME` or `${NAME}`, substituted when the request is sent. `$$`
is a literal dollar sign.

This is what keeps the history file clean: it stores `Bearer $API_TOKEN`, and
only the running process ever sees the token. An unset variable is refused by
name rather than sent as the literal text `$API_TOKEN`, which would fail
authentication in a confusing way.

A literal value in an `Authorization`, `Cookie`, `X-Api-Key` or
`Proxy-Authorization` header is flagged in the title bar and marked on the row,
because that value *will* be written to the history file.

## History

Every manual send is recorded at
`~/Library/Application Support/httpview/history.jsonl` on macOS, or
`$XDG_DATA_HOME/httpview/history.jsonl` on Linux. `--history` or
`HTTPVIEW_HISTORY` point it elsewhere, which is how you keep a separate
history per project.

Repeating the same call folds into one entry with a counter rather than
growing the list, the newest 500 are kept, and the file is written through a
temporary rename so an interrupted save cannot truncate it. One corrupt line
costs that entry, not the file.

`/` opens it with fuzzy filtering: `ordrs` finds
`POST http://localhost:8080/v1/orders`. The same ranking drives the completion
offered while you type a URL, where `Tab` accepts the whole stored request —
method, parameters, headers and body — not just its URL.

Auto-refresh deliberately does *not* record, so a watch left running overnight
cannot drown out what you actually did.

## Colour depth

Theme colours are 24-bit, and not every terminal can show them, so they are
downsampled to whatever the terminal advertises. Detection uses `COLORTERM`,
which is the only trustworthy signal: Apple Terminal reports
`TERM=xterm-256color` but cannot render true colour, and does not ignore the
sequence either — it reads `ESC[48;2;...m` as separate parameters and paints a
solid background. Pass `--color 24bit` if your terminal supports true colour
without saying so.

## Development

```sh
cargo test                    # unit tests, a loopback HTTP server, rendered UI
cargo clippy --all-targets

# What actually reaches the terminal, which the buffer tests cannot see:
python3 scripts/ansi-check.py "256" "COLORTERM=,TERM=xterm-256color" \
  target/release/httpview http://127.0.0.1:8000/
```

The end-to-end tests run against a throwaway server inside the test process.
Nothing in the suite leaves the machine, which also makes the timing and status
assertions deterministic.

## License

[MIT](LICENSE) © Samuel Remy
