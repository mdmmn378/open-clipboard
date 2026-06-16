//! Native X11 CLIPBOARD owner that serves several MIME targets at once.
//!
//! `xclip`/`wl-copy` can only advertise a single target per invocation, which
//! isn't enough for files: a file manager (Nautilus) wants
//! `x-special/gnome-copied-files`, other managers want `text/uri-list`, a
//! browser wants the image bytes or `text/plain` content. Here we become the
//! selection owner ourselves and answer each `SelectionRequest` with the right
//! representation, so one copy satisfies all of them.
//!
//! The owner must outlive the `copy` command (an X11 selection is only valid
//! while its owner is alive), so [`spawn_owner`] re-execs this binary as a
//! detached `__own` helper that runs [`own_clipboard`] until another app takes
//! the selection (SelectionClear) — at which point it exits cleanly.

use std::io::{Read, Write};
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};

use x11rb::COPY_DEPTH_FROM_PARENT;
use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::xproto::{
    AtomEnum, ChangeWindowAttributesAux, ConnectionExt as _, CreateWindowAux, EventMask, PropMode,
    Property, SELECTION_NOTIFY_EVENT, SelectionNotifyEvent, WindowClass,
};
use x11rb::wrapper::ConnectionExt as _;

use crate::error::{Error, Result};

/// A set of clipboard targets: MIME / atom name → raw bytes.
pub struct Payload {
    pub entries: Vec<(String, Vec<u8>)>,
}

impl Payload {
    pub fn new() -> Payload {
        Payload {
            entries: Vec::new(),
        }
    }

    pub fn add(&mut self, name: impl Into<String>, data: Vec<u8>) {
        self.entries.push((name.into(), data));
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Serialize as a length-prefixed stream (used to hand data to the helper).
    pub fn write_to(&self, w: &mut impl Write) -> std::io::Result<()> {
        for (name, data) in &self.entries {
            w.write_all(&(name.len() as u32).to_be_bytes())?;
            w.write_all(name.as_bytes())?;
            w.write_all(&(data.len() as u64).to_be_bytes())?;
            w.write_all(data)?;
        }
        Ok(())
    }

    /// Inverse of [`Payload::write_to`].
    pub fn read_from(r: &mut impl Read) -> std::io::Result<Payload> {
        let mut entries = Vec::new();
        loop {
            let mut len4 = [0u8; 4];
            match r.read_exact(&mut len4) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
                Err(e) => return Err(e),
            }
            let name_len = u32::from_be_bytes(len4) as usize;
            let mut name = vec![0u8; name_len];
            r.read_exact(&mut name)?;

            let mut len8 = [0u8; 8];
            r.read_exact(&mut len8)?;
            let data_len = u64::from_be_bytes(len8) as usize;
            let mut data = vec![0u8; data_len];
            r.read_exact(&mut data)?;

            entries.push((String::from_utf8_lossy(&name).into_owned(), data));
        }
        Ok(Payload { entries })
    }
}

/// Spawn a detached helper that owns the selection and serves `payload`.
///
/// Returns once the helper has acquired ownership (so an immediately following
/// paste sees the data). The helper keeps running in the background.
pub fn spawn_owner(payload: &Payload) -> Result<()> {
    let exe = std::env::current_exe()?;
    let mut child = Command::new(exe)
        .arg("__own")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0) // detach from our process group so Ctrl-C etc. don't kill it
        .spawn()?;

    // Hand over the payload, then close stdin so the helper sees EOF.
    {
        let mut stdin = child
            .stdin
            .take()
            .ok_or_else(|| Error::Usage("failed to open helper stdin".into()))?;
        payload.write_to(&mut stdin)?;
    }

    // Wait for the helper to confirm it owns the selection (one byte), then
    // detach. If it closed without confirming, ownership failed.
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| Error::Usage("failed to open helper stdout".into()))?;
    let mut ready = [0u8; 1];
    match stdout.read(&mut ready) {
        Ok(1) if ready[0] == b'R' => Ok(()),
        _ => Err(Error::Usage(
            "background clipboard owner failed to acquire the selection".into(),
        )),
    }
    // `child` is dropped here without waiting: the helper lives on and is
    // reaped by init once this process exits.
}

/// Own the CLIPBOARD selection and serve `payload` until ownership is lost.
///
/// Writes a single `R` byte to stdout once ownership is acquired, so the parent
/// can synchronize. Blocks until another application claims the selection.
pub fn own_clipboard(payload: Payload) -> Result<()> {
    if payload.is_empty() {
        return Ok(());
    }

    let (conn, screen_num) = x11rb::connect(None)
        .map_err(|e| Error::Usage(format!("cannot connect to X server: {e}")))?;
    let screen = &conn.setup().roots[screen_num];

    let win = conn.generate_id()?;
    conn.create_window(
        COPY_DEPTH_FROM_PARENT,
        win,
        screen.root,
        0,
        0,
        1,
        1,
        0,
        WindowClass::INPUT_OUTPUT,
        screen.root_visual,
        &CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE),
    )?;

    let clipboard = intern(&conn, "CLIPBOARD")?;
    let targets_atom = intern(&conn, "TARGETS")?;
    let timestamp_atom = intern(&conn, "TIMESTAMP")?;
    let incr_atom = intern(&conn, "INCR")?;
    let atom_type: u32 = AtomEnum::ATOM.into();
    let integer_type: u32 = AtomEnum::INTEGER.into();

    // Intern each advertised target name to an atom.
    let mut targets: Vec<(u32, Vec<u8>)> = Vec::with_capacity(payload.entries.len());
    for (name, data) in payload.entries {
        targets.push((intern(&conn, &name)?, data));
    }

    conn.set_selection_owner(win, clipboard, x11rb::CURRENT_TIME)?;
    conn.flush()?;
    if conn.get_selection_owner(clipboard)?.reply()?.owner != win {
        return Err(Error::Usage("failed to acquire CLIPBOARD ownership".into()));
    }

    // Signal readiness to the parent.
    let _ = std::io::stdout().write_all(b"R");
    let _ = std::io::stdout().flush();

    // Largest payload we can ship in one ChangeProperty; bigger uses INCR.
    let max_chunk = (conn.setup().maximum_request_length as usize)
        .saturating_mul(4)
        .saturating_sub(1024)
        .max(4096);

    loop {
        match conn.wait_for_event()? {
            Event::SelectionClear(e) if e.selection == clipboard => break,
            Event::SelectionRequest(req) if req.selection == clipboard => {
                // ICCCM: a property of 0 means an obsolete client; reply on the
                // target atom instead.
                let property = if req.property == x11rb::NONE {
                    req.target
                } else {
                    req.property
                };

                let mut granted = true;
                let mut incr: Option<&[u8]> = None;

                if req.target == targets_atom {
                    let mut list = vec![targets_atom, timestamp_atom];
                    list.extend(targets.iter().map(|(a, _)| *a));
                    conn.change_property32(
                        PropMode::REPLACE,
                        req.requestor,
                        property,
                        atom_type,
                        &list,
                    )?;
                } else if req.target == timestamp_atom {
                    conn.change_property32(
                        PropMode::REPLACE,
                        req.requestor,
                        property,
                        integer_type,
                        &[0u32],
                    )?;
                } else if let Some((_, data)) = targets.iter().find(|(a, _)| *a == req.target) {
                    if data.len() <= max_chunk {
                        conn.change_property8(
                            PropMode::REPLACE,
                            req.requestor,
                            property,
                            req.target,
                            data,
                        )?;
                    } else {
                        // Begin an INCR transfer: announce the size, ask for
                        // PropertyNotify on the requestor, finish after notify.
                        conn.change_window_attributes(
                            req.requestor,
                            &ChangeWindowAttributesAux::new()
                                .event_mask(EventMask::PROPERTY_CHANGE),
                        )?;
                        conn.change_property32(
                            PropMode::REPLACE,
                            req.requestor,
                            property,
                            incr_atom,
                            &[data.len() as u32],
                        )?;
                        incr = Some(data);
                    }
                } else {
                    granted = false;
                }

                send_notify(&conn, &req, if granted { property } else { x11rb::NONE })?;
                conn.flush()?;

                if let Some(data) = incr {
                    serve_incr(
                        &conn,
                        req.requestor,
                        property,
                        req.target,
                        clipboard,
                        data,
                        max_chunk,
                    )?;
                }
            }
            _ => {}
        }
    }

    Ok(())
}

/// Drive an INCR transfer: send one chunk each time the requestor deletes the
/// property, then a terminating zero-length chunk.
fn serve_incr(
    conn: &impl Connection,
    requestor: u32,
    property: u32,
    target: u32,
    clipboard: u32,
    data: &[u8],
    chunk: usize,
) -> Result<()> {
    let mut offset = 0usize;
    loop {
        // Wait for the requestor to consume (delete) the property.
        loop {
            match conn.wait_for_event()? {
                Event::PropertyNotify(p)
                    if p.window == requestor
                        && p.atom == property
                        && p.state == Property::DELETE =>
                {
                    break;
                }
                // Lost the selection mid-transfer: give up gracefully.
                Event::SelectionClear(e) if e.selection == clipboard => return Ok(()),
                _ => {}
            }
        }

        let end = (offset + chunk).min(data.len());
        conn.change_property8(
            PropMode::APPEND,
            requestor,
            property,
            target,
            &data[offset..end],
        )?;
        conn.flush()?;

        if offset >= data.len() {
            // The zero-length append above terminated the transfer.
            break;
        }
        offset = end;
    }
    Ok(())
}

fn send_notify(
    conn: &impl Connection,
    req: &x11rb::protocol::xproto::SelectionRequestEvent,
    property: u32,
) -> Result<()> {
    let event = SelectionNotifyEvent {
        response_type: SELECTION_NOTIFY_EVENT,
        sequence: 0,
        time: req.time,
        requestor: req.requestor,
        selection: req.selection,
        target: req.target,
        property,
    };
    conn.send_event(false, req.requestor, EventMask::NO_EVENT, event)?;
    Ok(())
}

fn intern(conn: &impl Connection, name: &str) -> Result<u32> {
    Ok(conn.intern_atom(false, name.as_bytes())?.reply()?.atom)
}
