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
selection doesn't provide. The only dependency is the pure-Rust
[`x11rb`](https://crates.io/crates/x11rb) crate (no C toolchain required), used
to serve rich file/image clipboard targets on X11.

## Install

**Prebuilt binary (Linux x86_64 / aarch64):**

```sh
curl -fsSL https://raw.githubusercontent.com/mdmmn378/open-clipboard/main/install.sh | sh
```

This downloads the latest statically-linked (musl) release into `~/.local/bin`.
Override with `OC_VERSION=v0.1.0`, `OC_BINDIR=/usr/local/bin`, or
`OC_REPO=owner/repo`. For system-clipboard support, also install `xclip` (X11)
or `wl-clipboard` (Wayland).

**From source:**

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

### Files and images

```sh
open-clipboard copy --type files ./photo.png    # copy an image
open-clipboard copy --type files ./report.pdf   # copy a file reference
open-clipboard paste                            # prints the stored path(s)
```

On an **X11** session, `copy --type files` spawns a tiny background process that
*owns* the clipboard and serves **every representation at once**, so a single
copy works everywhere:

| Where you paste                | Target served                  | Result                          |
| ------------------------------ | ------------------------------ | ------------------------------- |
| File manager (Nautilus, …)     | `x-special/gnome-copied-files`, `text/uri-list` | pastes the **actual file** |
| Browser / editor — **image**   | `image/png`, `image/jpeg`, …   | pastes the **picture**          |
| Text field — **text file**     | `text/plain` (+ UTF8\_STRING)  | pastes the file's **contents**  |

Large files (e.g. images) are transferred via the X11 `INCR` protocol, so size
isn't a limit. The owner exits automatically as soon as anything else takes the
clipboard.

> **Browser note:** pasting an *image* into a web chat (Slack, Discord, Gmail,
> ChatGPT, …) works because browsers read image bytes off the clipboard. Pasting
> an *arbitrary* file (PDF, zip) into a browser chat still won't attach it — web
> inputs only receive the path/text. That's a browser limitation no CLI can work
> around; native apps and file managers do accept the file reference.
>
> On **Wayland** the multi-target owner isn't implemented yet; file copies fall
> back to a single `text/uri-list` target via `wl-copy`. Images via `--type
> files` still work on X11; install `xclip`/`wl-clipboard` for system access.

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
| `src/x11.rs`          | Native X11 selection owner serving many MIME targets at once |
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

## Releasing

CI (`.github/workflows/ci.yml`) runs fmt + clippy + tests on every push/PR.
Pushing a `vX.Y.Z` tag triggers `.github/workflows/release.yml`, which builds
binaries for four Linux targets (x86_64 / aarch64 × gnu / musl), attaches
`.tar.gz` archives + `.sha256` checksums to a GitHub Release, and the install
script serves them.

To cut a release locally:

```sh
# 0. make sure everything is green
cargo fmt --all --check && cargo clippy --all-targets -- -D warnings && cargo test

# 1. bump the version in Cargo.toml (e.g. 0.1.0 -> 0.2.0), then refresh the lockfile
cargo build --release        # updates Cargo.lock with the new version

# 2. commit the version bump
git commit -am "release: v0.2.0"

# 3. tag and push (the tag is what triggers the release workflow)
git tag -a v0.2.0 -m "v0.2.0"
git push origin main --follow-tags
```

