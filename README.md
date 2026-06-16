# open-clipboard

A small, **headless-friendly** clipboard tool for Linux.

Most clipboard utilities (`xclip`, `xsel`, `wl-copy`) talk to an X11 or Wayland
selection. On a server, over SSH, in a container, or in CI there is no display,
so they fail with:

```
Error: Can't open display: (null)
```

`open-clipboard` gives you the best of both worlds:

- **On a graphical session** it mirrors text to (and reads from) the real
  X11/Wayland selection via `wl-copy`/`xclip`/`xsel`, so `Ctrl+V` in other apps
  works as expected.
- **Headless** (no `DISPLAY`/`WAYLAND_DISPLAY`, or no helper installed) it
  transparently falls back to a local file store — so it **never** fails with
  "Can't open display".

Either way you also get a searchable **history** that the raw X11/Wayland
selection doesn't provide. The tool itself has **no external Rust dependencies**.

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

## Shell completions

Generate a completion script for your shell (no extra dependencies — the script
is emitted by the binary itself):

```sh
# bash
open-clipboard completions bash > ~/.local/share/bash-completion/completions/open-clipboard

# zsh  (a dir on your $fpath; create one if needed and add it to ~/.zshrc)
open-clipboard completions zsh > ~/.zfunc/_open-clipboard

# fish
open-clipboard completions fish > ~/.config/fish/completions/open-clipboard.fish
```

Restart the shell (or `source` the file) and tab-completion will suggest
subcommands, the `--type text|files` and `--index` flags, and shell names.

## Exit codes

- `0` success
- `1` error, or `paste`/`list` on an empty clipboard

This makes it script-friendly:

```sh
open-clipboard paste >/dev/null 2>&1 && echo "clipboard has content"
```

## System clipboard integration

When a display is detected, the active selection is used for the *current*
entry:

- `copy` writes text into the system selection (and records it in history).
- `paste` (index 0) reads the **live** selection, so you see whatever any app
  last copied. Older history (`paste --index N`, `N > 0`) comes from the local
  store.
- `clear` empties both the local history and the system selection.

Detection order: Wayland (`wl-copy`/`wl-paste`) → X11 (`xclip` → `xsel`).
File-list entries (`--type files`) are kept in history only and aren't pushed to
the system selection yet.

Force local-only behaviour (e.g. for tests) with `OPEN_CLIPBOARD_NO_SYSTEM=1`.

## Storage

History lives under the first of these that is set:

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
| `src/system.rs`       | X11/Wayland bridge (wl-copy/xclip/xsel), display-gated     |
| `src/cli.rs`          | Argument parsing + command dispatch                       |
| `src/completions.rs`  | Hand-written bash/zsh/fish completion scripts             |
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
