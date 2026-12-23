//! Linux accessibility control inspection and actions (AT-SPI2 primary, CDP fallback).

use super::Platform;
use crate::platform::{cdp, linux_atspi, DesktopDriver};
use crate::types::{ControlInfo, WindowInfo};
use anyhow::{Result, bail};
use std::time::Duration;

impl Platform {
    pub(super) fn ax_controls_impl(&self, query: Option<&str>, window_id: Option<u32>) -> Result<(Option<WindowInfo>, Vec<ControlInfo>, Option<String>)> {
        let (bus_prop, active, wins) = self.with_x11(|s| {
            let prop = s.at_spi_bus_prop();
            let (act, ws) = s.list_windows()?;
            Ok((prop, act, ws))
        })?;
        let target = match window_id {
            Some(wid) => wins.iter().find(|w| w.id == wid).cloned().or(active),
            None => active,
        };
        let (win, mut controls, note) = linux_atspi::list_controls(bus_prop, target.clone(), query)?;
        let is_chromium = target.as_ref().is_some_and(|tw| cdp::is_chromium_app(&tw.app));
        let explicit_cdp_fallback = self.cdp_port.is_some() && controls.is_empty();
        if is_chromium || explicit_cdp_fallback {
            if let Some(port) = self.resolve_cdp_port(target.as_ref().map(|w| w.pid), &wins) {
                if let Ok((cdp_controls, cdp_note)) = cdp::list_controls(port, target.as_ref(), query) {
                    if !cdp_controls.is_empty() {
                        if controls.is_empty() {
                            return Ok((win.or(target), cdp_controls, Some(cdp_note)));
                        }
                        // AT-SPI on Chromium without --force-renderer-accessibility often exposes only
                        // browser toolbar chrome and 0 page controls; append CDP DOM controls so web elements are visible.
                        let merged_note = match note {
                            Some(n) => Some(format!("{n}; +{cdp_note}")),
                            None => Some(format!("AT-SPI2 + {cdp_note}")),
                        };
                        controls.extend(cdp_controls);
                        return Ok((win.or(target), controls, merged_note));
                    }
                }
            } else if is_chromium && controls.is_empty() && note.is_none() {
                let diag = if query.is_some() {
                    "0 matching controls (query missed or Chromium has no --remote-debugging-port)".to_string()
                } else {
                    "0 interactive controls exposed (Chromium without --force-renderer-accessibility or --remote-debugging-port)".to_string()
                };
                return Ok((win.or(target), controls, Some(diag)));
            }
        }
        Ok((win, controls, note))
    }

    pub(super) fn ax_press_impl(&self, id: &str, window_id: Option<u32>) -> Result<bool> {
        let (bus_prop, active, wins) = self.with_x11(|s| {
            let prop = s.at_spi_bus_prop();
            let (act, ws) = s.list_windows()?;
            Ok((prop, act, ws))
        })?;
        let target = match window_id {
            Some(wid) => wins.iter().find(|w| w.id == wid).cloned().or(active),
            None => active,
        };
        if id.starts_with("cdp:") {
            if let Some(port) = self.resolve_cdp_port(target.as_ref().map(|w| w.pid), &wins) {
                return cdp::press_control(port, target.as_ref(), id);
            }
            return Ok(false);
        }
        match linux_atspi::press_control(bus_prop, target, id)? {
            Some((ctrl, acted)) => {
                if acted {
                    return Ok(true);
                }
                if let Some(b) = ctrl.bounds {
                    let cx = b.x + b.w / 2;
                    let cy = b.y + b.h / 2;
                    self.click(cx, cy, 1, 1, &[])?;
                    return Ok(true);
                }
                bail!("AT-SPI DoAction failed for {:?} ({}) and control has no bounds", ctrl.name, ctrl.id)
            }
            None => Ok(false),
        }
    }

    pub(super) fn ax_fill_impl(&self, id: &str, text: &str, enter: bool, window_id: Option<u32>) -> Result<String> {
        let (bus_prop, active, wins) = self.with_x11(|s| {
            let prop = s.at_spi_bus_prop();
            let (act, ws) = s.list_windows()?;
            Ok((prop, act, ws))
        })?;
        let target = match window_id {
            Some(wid) => wins.iter().find(|w| w.id == wid).cloned().or(active),
            None => active,
        };
        if id.starts_with("cdp:") {
            if let Some(port) = self.resolve_cdp_port(target.as_ref().map(|w| w.pid), &wins) {
                let (ctrls, _) = cdp::list_controls(port, target.as_ref(), None)?;
                let ctrl = ctrls
                    .into_iter()
                    .find(|c| c.id == id)
                    .ok_or_else(|| anyhow::anyhow!("CDP control {id} not found"))?;
                if let Some(sel) = ctrl.selector {
                    let title = target.as_ref().map(|tw| tw.title.as_str());
                    let wid = target.as_ref().map(|tw| tw.id).unwrap_or(0);
                    if let Ok(mut sess) = cdp::CdpWebSession::connect_on_port(port, title, wid) {
                        sess.run_step(&crate::types::Step::WebFill {
                            selector: sel.clone(),
                            text: text.to_string(),
                            enter,
                        })?;
                        return Ok(format!("filled {id} ({sel}) via CDP"));
                    }
                }
                if let Some(b) = ctrl.bounds {
                    let cx = b.x + b.w / 2;
                    let cy = b.y + b.h / 2;
                    self.click(cx, cy, 1, 1, &[])?;
                    self.key("ctrl+a", 1)?;
                    self.paste_text(text, enter)?;
                    return Ok(format!("filled {id} via click+paste"));
                }
                bail!("CDP control {id} has no selector or bounds");
            }
            bail!("CDP port not detected for {id}");
        }
        match linux_atspi::fill_control(bus_prop, target, id, text)? {
            Some((ctrl, true)) => {
                if enter {
                    if let Some(b) = ctrl.bounds {
                        let _ = self.click(b.x + b.w / 2, b.y + b.h / 2, 1, 1, &[]);
                    }
                    self.key("enter", 1)?;
                }
                Ok(format!("filled {:?} ({}) via AT-SPI EditableText", ctrl.name, ctrl.id))
            }
            Some((ctrl, false)) => {
                if !ctrl.focused {
                    let b = ctrl.bounds.ok_or_else(|| {
                        anyhow::anyhow!(
                            "AT-SPI EditableText/GrabFocus unavailable for {:?} ({}) and control has no bounds",
                            ctrl.name, ctrl.id
                        )
                    })?;
                    let (sw, sh) = self.with_x11(|s| Ok((s.width, s.height)))?;
                    let cx = b.x + b.w / 2;
                    let cy = b.y + b.h / 2;
                    if cx >= 0 && cy >= 0 && cx < sw as i32 && cy < sh as i32 {
                        self.click(cx, cy, 1, 1, &[])?;
                    } else {
                        bail!(
                            "AT-SPI control {:?} ({}) is offscreen ({},{}) and GrabFocus failed",
                            ctrl.name, ctrl.id, cx, cy
                        );
                    }
                } else {
                    std::thread::sleep(Duration::from_millis(25));
                }
                self.key("ctrl+a", 1)?;
                self.paste_text(text, enter)?;
                Ok(format!("filled {:?} ({}) via focus+paste", ctrl.name, ctrl.id))
            }
            None => bail!("AX control {id} not found"),
        }
    }

    pub(super) fn ax_text_impl(&self, window_id: Option<u32>, max_chars: usize) -> Result<Option<String>> {
        let (bus_prop, active, wins) = self.with_x11(|s| {
            let prop = s.at_spi_bus_prop();
            let (act, ws) = s.list_windows()?;
            Ok((prop, act, ws))
        })?;
        let target = match window_id {
            Some(wid) => wins.iter().find(|w| w.id == wid).cloned().or(active),
            None => active,
        };
        let atspi = linux_atspi::extract_window_text(bus_prop, target.clone(), max_chars)?;
        if atspi.as_ref().is_some_and(|s| !s.trim().is_empty()) {
            return Ok(atspi);
        }
        if let Some(port) = self.resolve_cdp_port(target.as_ref().map(|w| w.pid), &wins) {
            if let Ok((_url, _title, text)) = cdp::read_page_text(port, target.as_ref(), max_chars) {
                if !text.trim().is_empty() {
                    return Ok(Some(text));
                }
            }
        }
        Ok(atspi)
    }
}
