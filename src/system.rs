//! System clipboard bridge (X11 / Wayland).
//!
//! This is the *optional* counterpart to the always-on file store. When a
//! display server and a supported helper tool are present, `copy` mirrors text
//! into the real selection (so `Ctrl+V` in other apps works) and `paste` reads
//! the live selection (so you get what other apps copied).
//!
//! When nothing is detected — headless box, SSH session, container, CI — this
//! module reports "unavailable" and the CLI falls back to the file store. It
//! never invokes a tool without a display, so it cannot trigger
//! `Error: Can't open display: (null)`.

use std::io::Write;
use std::process::{Command, Stdio};

use crate::error::Result;

/// Which helper tool drives the system selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tool {
    /// `wl-copy` / `wl-paste` (Wayland).
    WlClipboard,
    /// `xclip` (X11).
    Xclip,
    /// `xsel` (X11).
    Xsel,
}

/// A detected, usable system clipboard.
pub struct SystemClipboard {
    tool: Tool,
}

impl SystemClipboard {
    /// Detect an available system clipboard, or `None` when headless / no tool.
    ///
    /// Set `OPEN_CLIPBOARD_NO_SYSTEM=1` to force file-only behaviour even on a
    /// graphical session (useful for tests and scripting).
    pub fn detect() -> Option<SystemClipboard> {
        if env_truthy("OPEN_CLIPBOARD_NO_SYSTEM") {
            return None;
        }
        let on_wayland = env_nonempty("WAYLAND_DISPLAY").is_some();
        let on_x11 = env_nonempty("DISPLAY").is_some();

        if on_wayland && has("wl-copy") && has("wl-paste") {
            return Some(SystemClipboard {
                tool: Tool::WlClipboard,
            });
        }
        if on_x11 && has("xclip") {
            return Some(SystemClipboard { tool: Tool::Xclip });
        }
        if on_x11 && has("xsel") {
            return Some(SystemClipboard { tool: Tool::Xsel });
        }
        None
    }

    /// Human-readable name of the active tool (for diagnostics).
    pub fn tool_name(&self) -> &'static str {
        match self.tool {
            Tool::WlClipboard => "wl-clipboard",
            Tool::Xclip => "xclip",
            Tool::Xsel => "xsel",
        }
    }

    /// Write `data` to the system clipboard selection.
    pub fn set(&self, data: &[u8]) -> Result<()> {
        let mut cmd = match self.tool {
            Tool::WlClipboard => Command::new("wl-copy"),
            Tool::Xclip => {
                let mut c = Command::new("xclip");
                c.args(["-selection", "clipboard"]);
                c
            }
            Tool::Xsel => {
                let mut c = Command::new("xsel");
                c.args(["--clipboard", "--input"]);
                c
            }
        };

        // The helpers daemonize to own the selection; silence their fds so they
        // don't write to our stdout/stderr after we exit.
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;

        // Write the payload, then drop the handle to deliver EOF.
        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(data)?;
        }
        child.wait()?;
        Ok(())
    }

    /// Read the current system clipboard selection.
    pub fn get(&self) -> Result<Vec<u8>> {
        let output = match self.tool {
            Tool::WlClipboard => Command::new("wl-paste").arg("--no-newline").output()?,
            Tool::Xclip => Command::new("xclip")
                .args(["-selection", "clipboard", "-out"])
                .output()?,
            Tool::Xsel => Command::new("xsel")
                .args(["--clipboard", "--output"])
                .output()?,
        };
        // A non-zero status here typically just means "selection is empty"
        // (e.g. xclip's "target STRING not available"); treat it as empty
        // rather than an error so callers can fall back gracefully.
        if !output.status.success() {
            return Ok(Vec::new());
        }
        Ok(output.stdout)
    }

    /// Clear the system clipboard (best-effort, by setting empty content).
    pub fn clear(&self) -> Result<()> {
        self.set(b"")
    }
}

fn env_nonempty(key: &str) -> Option<String> {
    std::env::var(key).ok().filter(|v| !v.is_empty())
}

fn env_truthy(key: &str) -> bool {
    matches!(
        std::env::var(key).ok().as_deref(),
        Some("1") | Some("true") | Some("yes")
    )
}

/// Is `bin` an executable somewhere on `$PATH`?
fn has(bin: &str) -> bool {
    let Some(paths) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&paths).any(|dir| dir.join(bin).is_file())
}
