use rune::{TrayIcon, TrayItem};

use crate::daemon::WorldAppEntry;

pub(crate) fn tray_icon() -> TrayIcon {
    const SIZE: u32 = 44;
    let c = (SIZE as f32 - 1.0) * 0.5;
    let ang = -26.0_f32.to_radians();
    let (ca, sa) = (ang.cos(), ang.sin());
    let (ra, rb) = (17.5_f32, 6.4_f32);
    let sat_a = 28.0_f32.to_radians();
    let (sxl, syl) = (ra * sat_a.cos(), rb * sat_a.sin());
    let sx = c + sxl * ca + syl * sa;
    let sy = c - sxl * sa + syl * ca;

    let mut pixels = vec![0u8; (SIZE * SIZE * 4) as usize];
    for y in 0..SIZE {
        for x in 0..SIZE {
            let dx = x as f32 - c;
            let dy = y as f32 - c;
            let dist = (dx * dx + dy * dy).sqrt();
            let orb = (8.6 - dist).clamp(0.0, 1.0);
            let rx = dx * ca - dy * sa;
            let ry = dx * sa + dy * ca;
            let ex = rx / ra;
            let ey = ry / rb;
            let ed = (ex * ex + ey * ey).sqrt();
            let grad = ((ex / ra).powi(2) + (ey / rb).powi(2)).sqrt() + 1e-6;
            let d_ring = (ed - 1.0).abs() / grad;
            let mut ring = (1.65 - d_ring).clamp(0.0, 1.0);
            let orb_carved = if ry >= 0.0 && d_ring < 2.8 { 0.0 } else { orb };
            if ry < 0.0 && dist < 9.5 {
                ring = 0.0;
            }
            let sd = ((x as f32 - sx).powi(2) + (y as f32 - sy).powi(2)).sqrt();
            let sat = (2.6 - sd).clamp(0.0, 1.0);

            let alpha = (orb_carved.max(ring).max(sat) * 255.0).round() as u8;
            let idx = ((y * SIZE + x) * 4) as usize;
            pixels[idx..idx + 4].copy_from_slice(&[245, 245, 245, alpha]);
        }
    }
    TrayIcon::rgba(SIZE, SIZE, pixels).template(true)
}

pub(crate) fn build_tray_menu(apps: &[WorldAppEntry], inspector_on: bool) -> Vec<TrayItem> {
    let insp_label = if inspector_on {
        "OS Inspector (⌥⇧Click): On"
    } else {
        "OS Inspector (⌥⇧Click): Off"
    };
    let mut items = vec![
        TrayItem::action("open", "Open World"),
        TrayItem::action("palette", "Command Palette (⌘K)"),
        TrayItem::action("toggle_inspector", insp_label),
        TrayItem::Separator,
    ];
    for app in apps.iter().take(8) {
        items.push(TrayItem::action(
            format!("app:{}", app.id),
            app.title.clone(),
        ));
    }
    if !apps.is_empty() {
        items.push(TrayItem::Separator);
    }
    items.push(TrayItem::action("restart", "Restart Daemon"));
    items.push(TrayItem::action("quit", "Quit World"));
    items
}

