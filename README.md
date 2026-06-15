# open-clipboard

A small, **headless-friendly** clipboard tool for Linux.

Most clipboard utilities (`xclip`, `xsel`, `wl-copy`) talk to an X11 or Wayland
selection. On a server, over SSH, in a container, or in CI there is no display,
so they fail with:

```
Error: Can't open display: (null)
```

`open-clipboard` avoids this entirely by storing entries in a plain file under
your data directory. It has **no external dependencies** and behaves the same
everywhere — desktop, headless, or CI.

## Install

```sh
cargo build --release
# binary at target/release/open-clipboard
```

## Usage

```sh
open-clipboard copy "hello world"        # copy literal text
echo "piped text" | open-clipboard copy  # copy from stdin
open-clipboard paste                     # print the newest entry
open-clipboard paste --index 2           # print an older entry (0 = newest)
open-clipboard list                      # show history, newest first
open-clipboard remove 1                  # drop one entry
open-clipboard clear                     # drop everything
open-clipboard path                      # print the storage directory
```

### File references (early support)

```sh
open-clipboard copy --type files ./report.pdf ./notes.txt
open-clipboard paste     # prints the absolute paths, one per line
```

Paths are validated and canonicalized to absolute form when copied.

## Exit codes

- `0` success
- `1` error, or `paste`/`list` on an empty clipboard

This makes it script-friendly:

```sh
open-clipboard paste >/dev/null 2>&1 && echo "clipboard has content"
```

## Storage

Entries live under the first of these that is set:

1. `$OPEN_CLIPBOARD_DIR`
2. `$XDG_DATA_HOME/open-clipboard`
3. `$HOME/.local/share/open-clipboard`

History is capped at 100 entries (oldest pruned automatically). Each entry is a
small human-readable file:

```
kind: text
created: 1718000000
bytes: 5
---
hello
```

## Architecture / extending it

The code is organized so new content types and storage backends drop in without
touching the CLI:

| File                  | Responsibility                                            |
| --------------------- | --------------------------------------------------------- |
| `src/content.rs`      | `ClipItem` + `ClipKind` — the content model (extend here) |
| `src/backend/mod.rs`  | `ClipboardBackend` trait — the storage seam               |
| `src/backend/file.rs` | File-backed implementation (headless-safe)                |
| `src/cli.rs`          | Argument parsing + command dispatch                       |
| `src/error.rs`        | Shared error type                                         |

**To add full file operations**, extend `ClipKind`/`ClipItem` (the `Files`
variant and `ClipItem::paths()` are already wired up) and add a command in
`cli.rs`. **To add a system-clipboard backend** for when a display *is*
available, implement `ClipboardBackend` and select it at startup — the CLI is
backend-agnostic.

## Tests

```sh
cargo test
```
