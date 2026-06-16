//! Command-line interface: argument parsing and command dispatch.
//!
//! The CLI is deliberately thin — it parses arguments, talks to a
//! [`ClipboardBackend`], and formats output. All storage logic lives behind the
//! backend trait so the same commands work for any future backend.

use std::io::{IsTerminal, Read, Write};

use crate::backend::ClipboardBackend;
use crate::backend::file::FileBackend;
use crate::content::{ClipItem, ClipKind, now};
use crate::error::{Error, Result};
use crate::system::SystemClipboard;

const VERSION: &str = env!("CARGO_PKG_VERSION");
const NAME: &str = env!("CARGO_PKG_NAME");

/// Everything a command needs: the always-on history store plus an optional
/// live system clipboard (present only on a graphical session).
struct Context {
    backend: FileBackend,
    system: Option<SystemClipboard>,
}

/// Entry point used by `main`. Returns a process exit code.
pub fn run(args: Vec<String>) -> Result<i32> {
    let ctx = Context {
        backend: FileBackend::at_default_location()?,
        system: SystemClipboard::detect(),
    };
    dispatch(&ctx, args)
}

/// Dispatch parsed args against a context (separated out for testability).
fn dispatch(ctx: &Context, args: Vec<String>) -> Result<i32> {
    let mut args = args.into_iter();
    let command = args.next().unwrap_or_else(|| "help".to_string());
    let rest: Vec<String> = args.collect();

    match command.as_str() {
        // Hidden helper: become the background X11 selection owner. Reads a
        // serialized Payload from stdin (see x11::spawn_owner).
        "__own" => {
            let payload = crate::x11::Payload::read_from(&mut std::io::stdin().lock())?;
            crate::x11::own_clipboard(payload)?;
            Ok(0)
        }
        "copy" | "c" | "in" => cmd_copy(ctx, rest),
        "paste" | "p" | "out" | "get" => cmd_paste(ctx, rest),
        "list" | "ls" | "history" | "l" => cmd_list(&ctx.backend, rest),
        "remove" | "rm" | "del" => cmd_remove(&ctx.backend, rest),
        "clear" | "wipe" => cmd_clear(ctx),
        "path" | "where" => cmd_path(),
        "completions" | "completion" => cmd_completions(rest),
        "help" | "-h" | "--help" => {
            print!("{}", help_text());
            Ok(0)
        }
        "version" | "-V" | "--version" => {
            println!("{NAME} {VERSION}");
            Ok(0)
        }
        other => Err(Error::Usage(format!(
            "unknown command '{other}'\nRun `{NAME} help` for usage."
        ))),
    }
}

/// `copy [--type text|files] [TEXT...]`
///
/// With positional args they become the payload. With no args, stdin is read.
/// Text is also mirrored into the system selection when a display is present.
fn cmd_copy(ctx: &Context, args: Vec<String>) -> Result<i32> {
    let (kind, positionals) = take_type_flag(args)?;

    let item = match kind {
        ClipKind::Text => {
            if positionals.is_empty() {
                ClipItem::text(read_stdin("copy")?)
            } else {
                ClipItem::text(positionals.join(" "))
            }
        }
        ClipKind::Files => {
            let raw = if positionals.is_empty() {
                String::from_utf8_lossy(&read_stdin("copy")?)
                    .lines()
                    .map(|l| l.to_string())
                    .collect()
            } else {
                positionals
            };
            ClipItem::files(&canonicalize_paths(raw)?)
        }
    };

    // Mirror onto the live system clipboard so other apps can paste it.
    if let Some(sys) = &ctx.system
        && let Err(e) = mirror_to_system(sys, &item)
    {
        eprintln!(
            "{NAME}: warning: could not set system clipboard ({}): {e}",
            sys.tool_name()
        );
    }

    ctx.backend.store(item)?;
    Ok(0)
}

/// Push an item onto the live system selection with the right MIME targets.
///
/// - Text → plain selection (pasteable everywhere).
/// - Files on X11 → a native multi-target owner so the *same* copy works in the
///   file manager (`x-special/gnome-copied-files`), other managers
///   (`text/uri-list`), browser image paste (`image/png`) and text fields
///   (`text/plain` content) at once.
/// - Files on Wayland → best-effort single `text/uri-list` target.
fn mirror_to_system(sys: &SystemClipboard, item: &ClipItem) -> Result<()> {
    match item.kind {
        ClipKind::Text => sys.set(&item.payload),
        ClipKind::Files if sys.is_x11() => {
            let payload = build_file_payload(&item.paths())?;
            crate::x11::spawn_owner(&payload)
        }
        ClipKind::Files => {
            // Wayland fallback: one URI-list target (wl-copy is single-target).
            let uri_list = item
                .paths()
                .iter()
                .map(|p| file_uri(p))
                .collect::<Vec<_>>()
                .join("\r\n")
                + "\r\n";
            sys.set_target("text/uri-list", uri_list.as_bytes())
        }
    }
}

/// Build the multi-target clipboard payload for one or more files.
fn build_file_payload(paths: &[String]) -> Result<crate::x11::Payload> {
    let uris: Vec<String> = paths.iter().map(|p| file_uri(p)).collect();

    let mut payload = crate::x11::Payload::new();
    // File-manager paste (GNOME/Nautilus) and the generic URI list.
    payload.add(
        "x-special/gnome-copied-files",
        format!("copy\n{}", uris.join("\n")).into_bytes(),
    );
    payload.add("text/uri-list", (uris.join("\r\n") + "\r\n").into_bytes());

    // For a single file, also expose its content so apps that read data (not a
    // file reference) get something useful.
    if let [only] = paths {
        let mime = crate::content::guess_mime(only);
        let bytes = std::fs::read(only)?;
        if crate::content::is_image(mime) {
            // Browsers/editors paste this as the actual image.
            payload.add(mime, bytes);
        } else if mime.starts_with("text/") {
            // Browsers/editors paste the text content into a field.
            payload.add("text/plain;charset=utf-8", bytes.clone());
            payload.add("UTF8_STRING", bytes.clone());
            payload.add("STRING", bytes.clone());
            payload.add("text/plain", bytes);
        } else {
            payload.add(mime, bytes);
        }
    }
    Ok(payload)
}

/// Percent-encode an absolute path into a `file://` URI.
fn file_uri(path: &str) -> String {
    let mut uri = String::from("file://");
    for &b in path.as_bytes() {
        match b {
            b'/' | b'-' | b'_' | b'.' | b'~' | b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' => {
                uri.push(b as char)
            }
            _ => uri.push_str(&format!("%{b:02X}")),
        }
    }
    uri
}

/// `paste [--index N]` — write the entry to stdout. Empty clipboard => exit 1.
///
/// For the current entry (index 0) on a graphical session, the *live* system
/// selection is the source of truth, so you get whatever any app last copied.
/// Older history (index > 0) always comes from the local store.
fn cmd_paste(ctx: &Context, args: Vec<String>) -> Result<i32> {
    let index = take_index(args)?;

    if index == 0
        && let Some(sys) = &ctx.system
    {
        let data = sys.get()?;
        if !data.is_empty() {
            std::io::stdout().write_all(&data)?;
            return Ok(0);
        }
        // System clipboard empty: fall through to the local store.
    }

    match ctx.backend.get(index)? {
        Some(item) => {
            std::io::stdout().write_all(&item.payload)?;
            Ok(0)
        }
        None => {
            eprintln!("{NAME}: clipboard is empty");
            Ok(1)
        }
    }
}

/// `list` — show history, newest first, one entry per line.
fn cmd_list(backend: &dyn ClipboardBackend, _args: Vec<String>) -> Result<i32> {
    let history = backend.history()?;
    if history.is_empty() {
        eprintln!("{NAME}: clipboard is empty");
        return Ok(1);
    }
    let current = now();
    for (i, item) in history.iter().enumerate() {
        println!(
            "{i:>3}  {:<5}  {:>9}  {}",
            item.kind.as_str(),
            ago(current.saturating_sub(item.created)),
            item.preview(80),
        );
    }
    Ok(0)
}

/// `remove <INDEX>`
fn cmd_remove(backend: &dyn ClipboardBackend, args: Vec<String>) -> Result<i32> {
    let index = args
        .first()
        .ok_or_else(|| Error::Usage(format!("usage: {NAME} remove <INDEX>")))?
        .parse::<usize>()
        .map_err(|_| Error::Usage("INDEX must be a non-negative integer".into()))?;

    if backend.remove(index)? {
        Ok(0)
    } else {
        Err(Error::NotFound(format!(
            "no clipboard entry at index {index}"
        )))
    }
}

/// `clear` — wipe local history and, if present, the system selection.
fn cmd_clear(ctx: &Context) -> Result<i32> {
    ctx.backend.clear()?;
    if let Some(sys) = &ctx.system
        && let Err(e) = sys.clear()
    {
        eprintln!(
            "{NAME}: warning: could not clear system clipboard ({}): {e}",
            sys.tool_name()
        );
    }
    Ok(0)
}

/// `path` — print the storage directory (handy for debugging / scripting).
fn cmd_path() -> Result<i32> {
    let base = crate::backend::file::default_base_dir_public()?;
    println!("{}", base.display());
    Ok(0)
}

/// `completions <bash|zsh|fish>` — print a completion script to stdout.
fn cmd_completions(args: Vec<String>) -> Result<i32> {
    let shell = args
        .first()
        .ok_or_else(|| Error::Usage(format!("usage: {NAME} completions <bash|zsh|fish>")))?;
    print!("{}", crate::completions::script(shell)?);
    Ok(0)
}

// ---------------------------------------------------------------------------
// argument helpers
// ---------------------------------------------------------------------------

/// Extract a leading `--type/-t <kind>` flag, returning the kind + remaining
/// positionals. Defaults to `Text`.
fn take_type_flag(args: Vec<String>) -> Result<(ClipKind, Vec<String>)> {
    let mut kind = ClipKind::Text;
    let mut rest = Vec::new();
    let mut it = args.into_iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--type" | "-t" => {
                let value = it
                    .next()
                    .ok_or_else(|| Error::Usage("--type requires a value (text|files)".into()))?;
                kind = ClipKind::parse(&value)
                    .ok_or_else(|| Error::Usage(format!("unknown type '{value}'")))?;
            }
            other if other.starts_with("--type=") => {
                let value = &other["--type=".len()..];
                kind = ClipKind::parse(value)
                    .ok_or_else(|| Error::Usage(format!("unknown type '{value}'")))?;
            }
            "--" => {
                rest.extend(it.by_ref());
                break;
            }
            _ => rest.push(arg),
        }
    }
    Ok((kind, rest))
}

/// Extract an optional `--index/-n N` flag (or a bare positional integer).
/// Defaults to 0 (the current entry).
fn take_index(args: Vec<String>) -> Result<usize> {
    let mut it = args.into_iter();
    let Some(arg) = it.next() else {
        return Ok(0);
    };
    match arg.as_str() {
        "--index" | "-n" => {
            let value = it
                .next()
                .ok_or_else(|| Error::Usage("--index requires a value".into()))?;
            parse_index(&value)
        }
        other if other.starts_with("--index=") => parse_index(&other["--index=".len()..]),
        other => parse_index(other),
    }
}

fn parse_index(s: &str) -> Result<usize> {
    s.parse::<usize>()
        .map_err(|_| Error::Usage(format!("invalid index '{s}'")))
}

/// Canonicalize file paths, erroring if any does not exist.
fn canonicalize_paths(paths: Vec<String>) -> Result<Vec<String>> {
    let mut out = Vec::with_capacity(paths.len());
    for p in paths {
        if p.is_empty() {
            continue;
        }
        let canon = std::fs::canonicalize(&p)
            .map_err(|_| Error::NotFound(format!("no such file or directory: {p}")))?;
        out.push(canon.to_string_lossy().into_owned());
    }
    if out.is_empty() {
        return Err(Error::Usage("no file paths provided".into()));
    }
    Ok(out)
}

/// Read all of stdin, refusing to block on an interactive terminal.
fn read_stdin(cmd: &str) -> Result<Vec<u8>> {
    let stdin = std::io::stdin();
    if stdin.is_terminal() {
        return Err(Error::Usage(format!(
            "no input given. Provide text as arguments or pipe it in:\n  \
             {NAME} {cmd} \"some text\"\n  echo hello | {NAME} {cmd}"
        )));
    }
    let mut buf = Vec::new();
    stdin.lock().read_to_end(&mut buf)?;
    Ok(buf)
}

/// Render a coarse "time ago" label from a number of seconds.
fn ago(secs: u64) -> String {
    const MIN: u64 = 60;
    const HOUR: u64 = 60 * MIN;
    const DAY: u64 = 24 * HOUR;
    match secs {
        0..MIN => format!("{secs}s ago"),
        MIN..HOUR => format!("{}m ago", secs / MIN),
        HOUR..DAY => format!("{}h ago", secs / HOUR),
        _ => format!("{}d ago", secs / DAY),
    }
}

fn help_text() -> String {
    format!(
        "\
{NAME} {VERSION} — a headless-friendly clipboard with history.

On a graphical session it mirrors text to (and reads from) the real X11/Wayland
selection via wl-copy/xclip/xsel, so Ctrl+V in other apps just works. With no
display it transparently falls back to its local file store, so it never fails
with \"Can't open display\" — safe over SSH, in containers, and in CI.

USAGE:
    {NAME} <COMMAND> [ARGS]

COMMANDS:
    copy [TEXT...]        Copy TEXT (or piped stdin) onto the clipboard
    paste [--index N]     Print an entry to stdout (N=0 is newest, the default)
    list                  Show clipboard history (newest first)
    remove <INDEX>        Remove the entry at INDEX
    clear                 Remove all entries
    path                  Print the storage directory
    completions <SHELL>   Print a completion script (bash|zsh|fish)
    version               Print version
    help                  Show this help

OPTIONS:
    -t, --type <KIND>     Content type for `copy`: text (default) or files
    -n, --index <N>       Entry index for `paste` (0 = newest)

EXAMPLES:
    {NAME} copy \"hello world\"
    echo \"piped text\" | {NAME} copy
    {NAME} paste
    {NAME} paste --index 2
    {NAME} copy --type files ./photo.png        # paste the image into a browser chat
    {NAME} copy --type files ./report.pdf       # file reference (file managers, etc.)
    {NAME} list

FILES & IMAGES:
    `copy --type files` puts a file on the system clipboard. On X11 a background
    owner serves every representation at once, so a single copy works in:
      - the file manager (Nautilus etc.)  -> pastes the actual file
      - a browser/editor, for an image    -> pastes the picture
      - a text field, for a text file     -> pastes the file's contents
    Pasting a non-image file into a browser still only yields the path — that is
    a browser limitation, not the tool's.

STORAGE:
    History is stored under (first that is set):
      $OPEN_CLIPBOARD_DIR
      $XDG_DATA_HOME/open-clipboard
      $HOME/.local/share/open-clipboard

ENVIRONMENT:
    OPEN_CLIPBOARD_NO_SYSTEM=1   Ignore the system selection; use the local
                                 store only (forces headless behaviour).
"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn type_flag_parsing() {
        let (k, rest) = take_type_flag(vec!["-t".into(), "files".into(), "a".into()]).unwrap();
        assert_eq!(k, ClipKind::Files);
        assert_eq!(rest, vec!["a".to_string()]);

        let (k, rest) =
            take_type_flag(vec!["--type=text".into(), "hello".into(), "world".into()]).unwrap();
        assert_eq!(k, ClipKind::Text);
        assert_eq!(rest, vec!["hello".to_string(), "world".to_string()]);

        let (k, _) = take_type_flag(vec!["plain".into()]).unwrap();
        assert_eq!(k, ClipKind::Text);
    }

    #[test]
    fn double_dash_stops_flag_parsing() {
        let (k, rest) = take_type_flag(vec!["--".into(), "--type".into(), "x".into()]).unwrap();
        assert_eq!(k, ClipKind::Text);
        assert_eq!(rest, vec!["--type".to_string(), "x".to_string()]);
    }

    #[test]
    fn index_parsing() {
        assert_eq!(take_index(vec![]).unwrap(), 0);
        assert_eq!(take_index(vec!["3".into()]).unwrap(), 3);
        assert_eq!(take_index(vec!["-n".into(), "5".into()]).unwrap(), 5);
        assert_eq!(take_index(vec!["--index=7".into()]).unwrap(), 7);
        assert!(take_index(vec!["nope".into()]).is_err());
    }

    #[test]
    fn ago_labels() {
        assert_eq!(ago(5), "5s ago");
        assert_eq!(ago(120), "2m ago");
        assert_eq!(ago(7200), "2h ago");
        assert_eq!(ago(172800), "2d ago");
    }
}
