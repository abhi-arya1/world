//! Linux accessibility control inspection and actions (AT-SPI2).

use super::Platform;
use crate::platform::{linux_atspi, DesktopDriver};
use crate::types::{ControlInfo, WindowInfo};
use anyhow::{Result, bail};
use std::time::Duration;

impl Platform {
    pub(super) fn ax_controls_impl(
        &self,
        query: Option<&str>,
        window_id: Option<u32>,
    ) -> Result<(Option<WindowInfo>, Vec<ControlInfo>, Option<String>)> {
        let (bus_prop, active, wins) = self.with_x11(|s| {
            let prop = s.at_spi_bus_prop();
            let (act, ws) = s.list_windows()?;
            Ok((prop, act, ws))
        })?;
        let target = match window_id {
            Some(wid) => wins.iter().find(|w| w.id == wid).cloned().or(active),
            None => active,
        };
        linux_atspi::list_controls(bus_prop, target, query)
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
                bail!(
                    "AT-SPI DoAction failed for {:?} ({}) and control has no bounds",
                    ctrl.name,
                    ctrl.id
                )
            }
            None => Ok(false),
        }
    }

    pub(super) fn ax_fill_impl(
        &self,
        id: &str,
        text: &str,
        enter: bool,
        window_id: Option<u32>,
    ) -> Result<String> {
        let (bus_prop, active, wins) = self.with_x11(|s| {
            let prop = s.at_spi_bus_prop();
            let (act, ws) = s.list_windows()?;
            Ok((prop, act, ws))
        })?;
        let target = match window_id {
            Some(wid) => wins.iter().find(|w| w.id == wid).cloned().or(active),
            None => active,
        };
        match linux_atspi::fill_control(bus_prop, target, id, text)? {
            Some((ctrl, true)) => {
                if enter {
                    if let Some(b) = ctrl.bounds {
                        let _ = self.click(b.x + b.w / 2, b.y + b.h / 2, 1, 1, &[]);
                    }
                    self.key("enter", 1)?;
                }
                Ok(format!(
                    "filled {:?} ({}) via AT-SPI EditableText",
                    ctrl.name, ctrl.id
                ))
            }
            Some((ctrl, false)) => {
                if !ctrl.focused {
                    let b = ctrl.bounds.ok_or_else(|| {
                        anyhow::anyhow!(
                            "AT-SPI EditableText/GrabFocus unavailable for {:?} ({}) and control has no bounds",
                            ctrl.name,
                            ctrl.id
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
                            ctrl.name,
                            ctrl.id,
                            cx,
                            cy
                        );
                    }
                } else {
                    std::thread::sleep(Duration::from_millis(25));
                }
                self.key("ctrl+a", 1)?;
                self.paste_text(text, enter)?;
                Ok(format!(
                    "filled {:?} ({}) via focus+paste",
                    ctrl.name, ctrl.id
                ))
            }
            None => bail!("AX control {id} not found"),
        }
    }

    pub(super) fn ax_text_impl(
        &self,
        window_id: Option<u32>,
        max_chars: usize,
    ) -> Result<Option<String>> {
        let (bus_prop, active, wins) = self.with_x11(|s| {
            let prop = s.at_spi_bus_prop();
            let (act, ws) = s.list_windows()?;
            Ok((prop, act, ws))
        })?;
        let target = match window_id {
            Some(wid) => wins.iter().find(|w| w.id == wid).cloned().or(active),
            None => active,
        };
        linux_atspi::extract_window_text(bus_prop, target, max_chars)
    }
}
