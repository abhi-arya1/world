//! In-process pure-Rust X11 CLIPBOARD selection owner.

use anyhow::{Context, Result};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};
use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::xproto::{
    Atom, AtomEnum, ConnectionExt, CreateWindowAux, EventMask, PropMode, SelectionNotifyEvent,
    SelectionRequestEvent, Window, WindowClass,
};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as WrapperConnectionExt;

// ---------------------------------------------------------------------------
// In-process pure-Rust X11 CLIPBOARD selection owner
// ---------------------------------------------------------------------------

enum ClipboardCmd {
    Set { bytes: Vec<u8>, ack: mpsc::Sender<Result<()>> },
    Get { ack: mpsc::Sender<Result<String>> },
}

pub(super) struct ClipboardOwner {
    tx: mpsc::Sender<ClipboardCmd>,
}

impl ClipboardOwner {
    pub(super) fn spawn(display: &str) -> Result<Self> {
        let disp = display.to_string();
        let (tx, rx) = mpsc::channel::<ClipboardCmd>();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<()>>();
        thread::Builder::new()
            .name("world-x11-clipboard".into())
            .spawn(move || {
                let init = (|| -> Result<_> {
                    let (conn, screen_num) = RustConnection::connect(Some(&disp))?;
                    let root = conn.setup().roots[screen_num].root;
                    let win = conn.generate_id()?;
                    conn.create_window(
                        x11rb::COPY_DEPTH_FROM_PARENT,
                        win,
                        root,
                        0, 0, 1, 1, 0,
                        WindowClass::INPUT_ONLY,
                        0,
                        &CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE),
                    )?;
                    let intern = |n: &[u8]| -> Result<Atom> {
                        Ok(conn.intern_atom(false, n)?.reply()?.atom)
                    };
                    let clipboard = intern(b"CLIPBOARD")?;
                    let targets = intern(b"TARGETS")?;
                    let utf8 = intern(b"UTF8_STRING")?;
                    let text_plain = intern(b"text/plain;charset=utf-8")?;
                    let prop = intern(b"WORLD_CLIPBOARD_PROP")?;
                    let incr = intern(b"INCR")?;
                    conn.flush()?;
                    Ok((conn, win, clipboard, targets, utf8, text_plain, prop, incr))
                })();
                let (conn, win, clipboard, targets, utf8, text_plain, prop, incr) = match init {
                    Ok(v) => {
                        let _ = ready_tx.send(Ok(()));
                        v
                    }
                    Err(e) => {
                        let _ = ready_tx.send(Err(e));
                        return;
                    }
                };
                let mut payload: Vec<u8> = Vec::new();
                loop {
                    loop {
                        match rx.try_recv() {
                            Ok(ClipboardCmd::Set { bytes, ack }) => {
                                payload = bytes;
                                let r = conn
                                    .set_selection_owner(win, clipboard, x11rb::CURRENT_TIME)
                                    .and_then(|_| conn.flush())
                                    .map_err(anyhow::Error::from);
                                let _ = ack.send(r);
                            }
                            Ok(ClipboardCmd::Get { ack }) => {
                                let res = read_x11_clipboard_selection(
                                    &conn, win, clipboard, targets, utf8, text_plain, prop, incr, &payload,
                                );
                                let _ = ack.send(res);
                            }
                            Err(mpsc::TryRecvError::Empty) => break,
                            Err(mpsc::TryRecvError::Disconnected) => return,
                        }
                    }
                    loop {
                        match conn.poll_for_event() {
                            Ok(Some(Event::SelectionRequest(req))) => {
                                handle_selection_request(
                                    &conn, &req, clipboard, targets, utf8, text_plain, &payload,
                                );
                            }
                            Ok(Some(_)) => continue,
                            Ok(None) => break,
                            Err(_) => return,
                        }
                    }
                    thread::sleep(Duration::from_millis(4));
                }
            })?;
        ready_rx.recv().context("clipboard thread failed")??;
        Ok(Self { tx })
    }

    pub(super) fn set(&self, text: &str) -> Result<()> {
        let (ack_tx, ack_rx) = mpsc::channel();
        self.tx
            .send(ClipboardCmd::Set { bytes: text.as_bytes().to_vec(), ack: ack_tx })
            .map_err(|_| anyhow::anyhow!("clipboard thread exited"))?;
        ack_rx
            .recv_timeout(Duration::from_secs(3))
            .map_err(|_| anyhow::anyhow!("clipboard thread ack timed out"))?
    }

    pub(super) fn get(&self) -> Result<String> {
        let (ack_tx, ack_rx) = mpsc::channel();
        self.tx
            .send(ClipboardCmd::Get { ack: ack_tx })
            .map_err(|_| anyhow::anyhow!("clipboard thread exited"))?;
        ack_rx
            .recv_timeout(Duration::from_secs(3))
            .map_err(|_| anyhow::anyhow!("clipboard thread get timed out"))?
    }
}

/// Pure-Rust X11 CLIPBOARD selection reader (handles own-ownership, UTF8_STRING/text/plain/STRING, and INCR transfers).
#[allow(clippy::too_many_arguments)]
fn read_x11_clipboard_selection(
    conn: &RustConnection,
    win: Window,
    clipboard: Atom,
    targets: Atom,
    utf8: Atom,
    text_plain: Atom,
    prop: Atom,
    incr: Atom,
    own_payload: &[u8],
) -> Result<String> {
    let owner = conn.get_selection_owner(clipboard)?.reply()?.owner;
    if owner == x11rb::NONE {
        return Ok(String::new());
    }
    if owner == win {
        return Ok(String::from_utf8_lossy(own_payload).into_owned());
    }

    let candidate_targets = [utf8, text_plain, Atom::from(AtomEnum::STRING)];
    for &target in &candidate_targets {
        let _ = conn.delete_property(win, prop);
        conn.convert_selection(win, clipboard, target, prop, x11rb::CURRENT_TIME)?;
        conn.flush()?;

        let deadline = Instant::now() + Duration::from_millis(600);
        let mut notified_prop: Option<Atom> = None;
        while Instant::now() < deadline {
            match conn.poll_for_event()? {
                Some(Event::SelectionRequest(req)) => {
                    handle_selection_request(conn, &req, clipboard, targets, utf8, text_plain, own_payload);
                }
                Some(Event::SelectionNotify(ev)) if ev.selection == clipboard => {
                    notified_prop = Some(ev.property);
                    break;
                }
                Some(_) => continue,
                None => thread::sleep(Duration::from_millis(3)),
            }
        }

        let Some(p) = notified_prop else {
            continue;
        };
        if p == Atom::from(AtomEnum::NONE) {
            continue;
        }

        let reply = conn.get_property(true, win, p, AtomEnum::ANY, 0, 1024 * 1024)?.reply()?;
        if reply.type_ == incr {
            let mut acc = Vec::new();
            let incr_deadline = Instant::now() + Duration::from_millis(2000);
            while Instant::now() < incr_deadline {
                match conn.poll_for_event()? {
                    Some(Event::SelectionRequest(req)) => {
                        handle_selection_request(conn, &req, clipboard, targets, utf8, text_plain, own_payload);
                    }
                    Some(Event::PropertyNotify(pe))
                        if pe.window == win
                            && pe.atom == p
                            && pe.state == x11rb::protocol::xproto::Property::NEW_VALUE =>
                    {
                        let chunk = conn.get_property(true, win, p, AtomEnum::ANY, 0, 1024 * 1024)?.reply()?;
                        if chunk.value.is_empty() {
                            break;
                        }
                        acc.extend_from_slice(&chunk.value);
                        if acc.len() > 8 * 1024 * 1024 {
                            break;
                        }
                    }
                    Some(_) => continue,
                    None => thread::sleep(Duration::from_millis(3)),
                }
            }
            return Ok(String::from_utf8_lossy(&acc).into_owned());
        }
        return Ok(String::from_utf8_lossy(&reply.value).into_owned());
    }
    Ok(String::new())
}

fn handle_selection_request(
    conn: &RustConnection,
    req: &SelectionRequestEvent,
    clipboard: Atom,
    targets: Atom,
    utf8: Atom,
    text_plain: Atom,
    payload: &[u8],
) {
    let mut property = if req.property == Atom::from(AtomEnum::NONE) {
        req.target
    } else {
        req.property
    };
    if req.selection != clipboard {
        property = Atom::from(AtomEnum::NONE);
    } else if req.target == targets {
        let supported = [targets, utf8, text_plain, Atom::from(AtomEnum::STRING)];
        if conn
            .change_property32(PropMode::REPLACE, req.requestor, property, AtomEnum::ATOM, &supported)
            .is_err()
        {
            property = Atom::from(AtomEnum::NONE);
        }
    } else if req.target == utf8
        || req.target == text_plain
        || req.target == Atom::from(AtomEnum::STRING)
    {
        if conn
            .change_property8(PropMode::REPLACE, req.requestor, property, req.target, payload)
            .is_err()
        {
            property = Atom::from(AtomEnum::NONE);
        }
    } else {
        property = Atom::from(AtomEnum::NONE);
    }
    let notify = SelectionNotifyEvent {
        response_type: x11rb::protocol::xproto::SELECTION_NOTIFY_EVENT,
        sequence: 0,
        time: req.time,
        requestor: req.requestor,
        selection: req.selection,
        target: req.target,
        property,
    };
    let _ = conn.send_event(false, req.requestor, EventMask::NO_EVENT, notify);
    let _ = conn.flush();
}

// ---------------------------------------------------------------------------
// X11 Engine
// ---------------------------------------------------------------------------

