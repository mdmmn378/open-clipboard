//! open-clipboard — a small, headless-friendly clipboard tool.
//!
//! It stores clipboard entries in a plain file under the user's data directory
//! instead of talking to an X11/Wayland selection, so it works the same on a
//! desktop, over SSH, in a container, or in CI — and never fails with
//! `Error: Can't open display: (null)`.

mod backend;
mod cli;
mod completions;
mod content;
mod error;
mod system;
mod x11;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match cli::run(args) {
        Ok(code) => std::process::exit(code),
        Err(e) => {
            eprintln!("{}: {e}", env!("CARGO_PKG_NAME"));
            std::process::exit(1);
        }
    }
}
