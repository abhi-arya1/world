//! D-Bus connection and low-level AT-SPI2 RPC helpers.

use crate::types::Rect;
use anyhow::{Context, Result, anyhow};
use zbus::blocking::Connection as DbusConnection;
use zbus::zvariant::OwnedObjectPath;

/// Resolve the AT-SPI2 D-Bus address for an X11 display:
/// 1) X11 root window `AT_SPI_BUS` property (exact match for VNC/Xvfb/multi-display setups like :5)
/// 2) `AT_SPI_BUS_ADDRESS` env var
/// 3) Session bus `org.a11y.Bus.GetAddress`
pub fn resolve_atspi_bus_address(x11_root_prop: Option<String>) -> Result<String> {
    if let Some(addr) = x11_root_prop {
        let trimmed = addr.trim();
        if !trimmed.is_empty() {
            return Ok(trimmed.to_string());
        }
    }
    if let Ok(env_addr) = std::env::var("AT_SPI_BUS_ADDRESS") {
        let trimmed = env_addr.trim();
        if !trimmed.is_empty() {
            return Ok(trimmed.to_string());
        }
    }
    let session = DbusConnection::session().context("failed to connect to D-Bus session bus")?;
    let reply = session
        .call_method(
            Some("org.a11y.Bus"),
            "/org/a11y/bus",
            Some("org.a11y.Bus"),
            "GetAddress",
            &(),
        )
        .context("org.a11y.Bus.GetAddress failed")?;
    let addr: String = reply.body().deserialize()?;
    if addr.trim().is_empty() {
        return Err(anyhow!("AT-SPI bus address is empty"));
    }
    Ok(addr)
}

pub(super) fn connect_a11y(x11_root_prop: Option<String>) -> Result<DbusConnection> {
    let addr = resolve_atspi_bus_address(x11_root_prop)?;
    zbus::blocking::connection::Builder::address(addr.as_str())
        .with_context(|| format!("invalid AT-SPI bus address {addr:?}"))?
        .build()
        .with_context(|| format!("failed to connect to AT-SPI bus {addr:?}"))
}

pub(super) fn get_children(conn: &DbusConnection, dest: &str, path: &str) -> Vec<(String, OwnedObjectPath)> {
    let Ok(reply) = conn.call_method(
        Some(dest),
        path,
        Some("org.a11y.atspi.Accessible"),
        "GetChildren",
        &(),
    ) else {
        return Vec::new();
    };
    reply.body().deserialize().unwrap_or_default()
}

pub(super) fn get_string_prop(conn: &DbusConnection, dest: &str, path: &str, prop: &str) -> String {
    let Ok(reply) = conn.call_method(
        Some(dest),
        path,
        Some("org.freedesktop.DBus.Properties"),
        "Get",
        &("org.a11y.atspi.Accessible", prop),
    ) else {
        return String::new();
    };
    let val: Result<zbus::zvariant::OwnedValue, _> = reply.body().deserialize();
    match val {
        Ok(v) => String::try_from(v).unwrap_or_default(),
        Err(_) => String::new(),
    }
}

pub(super) fn get_role_name(conn: &DbusConnection, dest: &str, path: &str) -> String {
    let Ok(reply) = conn.call_method(
        Some(dest),
        path,
        Some("org.a11y.atspi.Accessible"),
        "GetRoleName",
        &(),
    ) else {
        return String::new();
    };
    reply.body().deserialize::<String>().unwrap_or_default()
}

pub(super) fn get_state(conn: &DbusConnection, dest: &str, path: &str) -> Vec<u32> {
    let Ok(reply) = conn.call_method(
        Some(dest),
        path,
        Some("org.a11y.atspi.Accessible"),
        "GetState",
        &(),
    ) else {
        return Vec::new();
    };
    reply.body().deserialize::<Vec<u32>>().unwrap_or_default()
}

pub(super) fn get_extents(conn: &DbusConnection, dest: &str, path: &str) -> Option<Rect> {
    // CoordType::SCREEN = 0
    let reply = conn
        .call_method(
            Some(dest),
            path,
            Some("org.a11y.atspi.Component"),
            "GetExtents",
            &(0u32,),
        )
        .ok()?;
    let (x, y, w, h): (i32, i32, i32, i32) = reply.body().deserialize().ok()?;
    let r = Rect { x, y, w, h };
    r.is_valid().then_some(r)
}

pub(super) fn get_text_snippet(conn: &DbusConnection, dest: &str, path: &str) -> Option<String> {
    let reply = conn
        .call_method(
            Some(dest),
            path,
            Some("org.a11y.atspi.Text"),
            "GetText",
            &(0i32, 120i32),
        )
        .ok()?;
    let s: String = reply.body().deserialize().ok()?;
    let trimmed = s.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

pub(super) fn get_conn_pid(conn: &DbusConnection, bus_name: &str) -> Option<u32> {
    let reply = conn
        .call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"),
            "GetConnectionUnixProcessID",
            &(bus_name,),
        )
        .ok()?;
    reply.body().deserialize::<u32>().ok()
}

pub(super) fn scroll_to_anywhere(conn: &DbusConnection, dest: &str, path: &str) -> bool {
    // ATSPI_SCROLL_ANYWHERE = 6
    let Ok(reply) = conn.call_method(
        Some(dest),
        path,
        Some("org.a11y.atspi.Component"),
        "ScrollTo",
        &(6u32,),
    ) else {
        return false;
    };
    reply.body().deserialize::<bool>().unwrap_or(false)
}

pub(super) fn grab_focus(conn: &DbusConnection, dest: &str, path: &str) -> bool {
    let Ok(reply) = conn.call_method(
        Some(dest),
        path,
        Some("org.a11y.atspi.Component"),
        "GrabFocus",
        &(),
    ) else {
        return false;
    };
    reply.body().deserialize::<bool>().unwrap_or(false)
}

pub(super) fn do_action(conn: &DbusConnection, dest: &str, path: &str) -> bool {
    let Ok(reply) = conn.call_method(
        Some(dest),
        path,
        Some("org.a11y.atspi.Action"),
        "DoAction",
        &(0i32,),
    ) else {
        return false;
    };
    reply.body().deserialize::<bool>().unwrap_or(false)
}

pub(super) fn set_editable_text(conn: &DbusConnection, dest: &str, path: &str, text: &str) -> bool {
    let Ok(reply) = conn.call_method(
        Some(dest),
        path,
        Some("org.a11y.atspi.EditableText"),
        "SetTextContents",
        &(text,),
    ) else {
        return false;
    };
    if !reply.body().deserialize::<bool>().unwrap_or(false) {
        return false;
    }
    // Read-back verification so silent no-ops fall back to click+paste
    if let Some(readback) = get_text_full(conn, dest, path, text.chars().count().max(64) as i32 + 16) {
        readback == text
    } else {
        true
    }
}

pub(super) fn get_text_full(conn: &DbusConnection, dest: &str, path: &str, max_len: i32) -> Option<String> {
    let reply = conn
        .call_method(
            Some(dest),
            path,
            Some("org.a11y.atspi.Text"),
            "GetText",
            &(0i32, max_len),
        )
        .ok()?;
    reply.body().deserialize::<String>().ok()
}

