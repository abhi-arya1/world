mod bridge;
mod daemon;
mod design;
mod displays_ui;
mod icons;
mod inspector;
mod settings;
mod settings_view;
mod user_config;
mod overlays;
mod tray;
mod updater;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bridge::{make_script_palette, open_url_detached, world_script_options};
use daemon::{DaemonSnapshot, DaemonSupervisor};
use overlays::{
    ApprovalOverlayState, AskWorkspaceContext, InspectHudState, InspectRingState, PaletteState,
    approval_overlay_view, clamp_hud_rect, dispatch_palette_ask, inspect_hud_view,
    inspect_ring_view, palette_view, place_palette_centered,
};
use tray::{build_tray_menu, tray_icon};
use design::{
    Palette, centered_stage, orbital_mark, primary_button, rad, raised_panel, send_orb,
    shortcut_badge, ty, ui_icon,
};
use rune::{
    Align, App, AppHandle, AppSpec, Color, ColorScheme, Cx, DisplayTarget, El, Key, KeyEvent,
    OverlayHandle, OverlayPlacement, OverlaySpec, Pixels, ScreenEdge, SharedWindowSpec, TextEdit,
    Titlebar, Tray, TrayEvent, TraySpec, Tx, Waker, WindowOptions,
    WindowSpec, col, el, row, text, text_input,
};
use settings::{AppSettings, AppearanceMode};
use settings_view::{SettingsSection, settings_view};
use rune_psychoscript::{Data, Script, Sources};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum DaemonTransition {
    Starting,
    Stopping,
    SwitchingTailscale { old_pid: u32, target_enabled: bool },
}

struct PopoutSlot {
    app_id: String,
    title: String,
    script: Script,
}

pub(crate) struct HostState {
    snap: DaemonSnapshot,
    daemon_transition: Option<(DaemonTransition, std::time::Instant)>,
    tailscale_info_open: bool,
    perms: inspector::PermissionsStatus,
    perms_dismissed: bool,
    settings: AppSettings,
    user_overlay: user_config::UserScriptOverlay,
    show_settings: bool,
    show_displays: bool,
    selected_display: Option<String>,
    display_frame: Option<Pixels>,
    pip_visible: bool,
    pip_overlay: Option<OverlayHandle<displays_ui::DisplayPipState>>,
    settings_section: SettingsSection,
    active_app: Option<String>,
    script: Option<Script>,
    script_dir: Option<PathBuf>,
    popouts: [Option<PopoutSlot>; 4],
    waker: Option<Waker>,
    self_handle: Option<AppHandle<HostState>>,
    supervisor: Option<Arc<DaemonSupervisor>>,
    launcher: Option<AppHandle<PaletteState>>,
    window_rect: Arc<Mutex<Option<[f32; 4]>>>,
    home_prompt: TextEdit,
    status_note: Option<String>,
    show_whats_new: bool,
    update_phase: updater::UpdatePhase,
}

impl HostState {
    pub(crate) fn set_status_note(&mut self, note: String) {
        self.status_note = Some(note);
    }

    fn ask_workspace_context(&self, source: &'static str) -> AskWorkspaceContext {
        AskWorkspaceContext {
            source,
            active_space: self.active_app.clone(),
            active_display: self.selected_display.clone(),
            hostname: self.snap.hostname.clone(),
            spaces_count: self.snap.apps.len(),
            displays_count: self.snap.displays.len(),
        }
    }

    fn submit_home_ask(&mut self) {
        let prompt = self.home_prompt.text.trim().to_string();
        if prompt.is_empty() {
            return;
        }
        let ws = self.ask_workspace_context("home_capsule");
        self.home_prompt.clear();
        self.status_note = Some("Sending…".to_string());
        let host = self.self_handle.clone();
        dispatch_palette_ask(
            prompt,
            ws,
            Some(Box::new(move |delivery| {
                let line = delivery.status_line();
                if let Some(h) = host {
                    h.update(move |st, _| st.set_status_note(line));
                }
            })),
        );
    }

    fn reload_user_config(&mut self) {
        let overlay = user_config::load_user_script();
        let mut s = AppSettings::load();
        user_config::apply_overlay(&mut s, &overlay);
        self.settings = s;
        self.user_overlay = overlay;
        self.sync_script_palettes();
    }

    fn new() -> Self {
        let snap = daemon::fetch_snapshot();
        let perms = inspector::check_permissions();
        let user_overlay = user_config::load_user_script();
        let mut settings = AppSettings::load();
        user_config::apply_overlay(&mut settings, &user_overlay);
        let initial_transition = if !snap.online {
            Some((DaemonTransition::Starting, std::time::Instant::now()))
        } else {
            None
        };
        let mut s = Self {
            snap,
            daemon_transition: initial_transition,
            tailscale_info_open: false,
            perms,
            perms_dismissed: false,
            settings,
            user_overlay,
            show_settings: false,
            show_displays: false,
            selected_display: None,
            display_frame: None,
            pip_visible: false,
            pip_overlay: None,
            settings_section: SettingsSection::Themes,
            active_app: None,
            script: None,
            script_dir: None,
            popouts: [None, None, None, None],
            waker: None,
            self_handle: None,
            supervisor: None,
            launcher: None,
            window_rect: Arc::new(Mutex::new(None)),
            home_prompt: {
                let mut t = TextEdit::new("");
                t.focused = true;
                t
            },
            status_note: None,
            show_whats_new: updater::consume_first_open_after_update(),
            update_phase: updater::UpdatePhase::Idle,
        };
        let mut args = std::env::args().skip(1);
        while let Some(a) = args.next() {
            if a == "--app" {
                if let Some(id) = args.next() {
                    s.open_app(&id);
                }
            } else if a == "--preview-setup" {
                s.perms = inspector::PermissionsStatus {
                    accessibility: false,
                    screen_recording: true,
                };
            } else if a == "--preview-settings" {
                s.perms_dismissed = true;
                s.show_settings = true;
            } else if a == "--preview-server" {
                s.perms_dismissed = true;
                s.show_settings = true;
                s.settings_section = settings_view::SettingsSection::Server;
                s.snap.tailscale_ip = None;
                s.snap.tailscale_url = None;
                s.snap.tailscale_dns = None;
                s.snap.tailscale_auth_url = None;
            } else if a == "--preview-displays" {
                s.perms_dismissed = true;
                s.show_displays = true;
                if let Some(first) = s.snap.displays.first() {
                    s.selected_display = Some(first.id.clone());
                    if let Some((w, h, rgba)) = daemon::fetch_display_frame_rgba(&first.id) {
                        s.display_frame = Some(Pixels::from_rgba(w, h, rgba));
                    }
                }
            }
        }
        s
    }

    pub(crate) fn sync_script_palettes(&self) {
        let pal = make_script_palette(self.settings.clone());
        if let Some(script) = &self.script {
            script.set_palette(pal.clone());
        }
        for slot in self.popouts.iter().flatten() {
            slot.script.set_palette(pal.clone());
        }
    }

    fn open_app(&mut self, app_id: &str) {
        let Some(entry) = self.snap.apps.iter().find(|a| a.id == app_id).cloned() else {
            self.status_note = Some(format!("App '{}' not found", app_id));
            return;
        };
        let dir = PathBuf::from(&entry.dir);
        let init_js = dir.join("init.js");
        if init_js.is_file() {
            if let Ok(sources) = Sources::from_dir(&dir) {
                let opts = world_script_options(entry.id.clone(), self.settings.clone());
                let script = Script::with_options(&entry.id, sources, opts);
                if let Some(w) = &self.waker {
                    script.set_waker(w.clone());
                }
                if let Err(e) = script.watch(&dir) {
                    eprintln!("world-app: watch failed for {}: {e}", dir.display());
                }
                self.script = Some(script);
                self.script_dir = Some(dir);
                self.active_app = Some(entry.id);
                self.show_settings = false;
                self.status_note = None;
                return;
            }
        }
        self.script = None;
        self.script_dir = Some(dir);
        self.active_app = Some(entry.id);
        self.show_settings = false;
        self.status_note = Some("This space runs in the browser.".to_string());
    }

    fn open_app_window(&mut self, app_id: &str, tx: &mut Tx) {
        let Some(entry) = self.snap.apps.iter().find(|a| a.id == app_id).cloned() else {
            return;
        };
        let dir = PathBuf::from(&entry.dir);
        if !dir.join("init.js").is_file() {
            let url = format!("http://127.0.0.1:{}/apps/{}/", daemon::BRIDGE_PORT, entry.id);
            open_url_detached(&url);
            return;
        }
        // Pick an existing slot for this app_id, or the first empty slot, or recycle slot 3
        let slot_idx = self
            .popouts
            .iter()
            .position(|p| p.as_ref().is_some_and(|s| s.app_id == entry.id))
            .or_else(|| self.popouts.iter().position(|p| p.is_none()))
            .unwrap_or(3);

        if let Ok(sources) = Sources::from_dir(&dir) {
            let opts = world_script_options(entry.id.clone(), self.settings.clone());
            let script = Script::with_options(&format!("{}-win-{slot_idx}", entry.id), sources, opts);
            if let Some(w) = &self.waker {
                script.set_waker(w.clone());
            }
            let _ = script.watch(&dir);
            self.popouts[slot_idx] = Some(PopoutSlot {
                app_id: entry.id.clone(),
                title: entry.title.clone(),
                script,
            });
            let win_key = format!("world-space-{slot_idx}");
            let cs = match self.settings.appearance {
                AppearanceMode::System => ColorScheme::System,
                AppearanceMode::Dark => ColorScheme::Dark,
                AppearanceMode::Light => ColorScheme::Light,
            };
            let spec = match slot_idx {
                0 => SharedWindowSpec::new(&win_key, &entry.title, (960.0, 680.0), popout_view_0)
                    .on_key(popout_key_0)
                    .on_close(|s, _| s.popouts[0] = None),
                1 => SharedWindowSpec::new(&win_key, &entry.title, (960.0, 680.0), popout_view_1)
                    .on_key(popout_key_1)
                    .on_close(|s, _| s.popouts[1] = None),
                2 => SharedWindowSpec::new(&win_key, &entry.title, (960.0, 680.0), popout_view_2)
                    .on_key(popout_key_2)
                    .on_close(|s, _| s.popouts[2] = None),
                _ => SharedWindowSpec::new(&win_key, &entry.title, (960.0, 680.0), popout_view_3)
                    .on_key(popout_key_3)
                    .on_close(|s, _| s.popouts[3] = None),
            }
            .min_size((480.0, 360.0))
            .titlebar(Titlebar::new(TITLEBAR_H).traffic_lights(TRAFFIC_LIGHTS.0, TRAFFIC_LIGHTS.1))
            .color_scheme(cs);
            tx.open_shared_window(spec);
        }
    }
}

fn dispatch_script_key(script: &Script, ev: &KeyEvent) -> bool {
    let key_name = match ev.key {
        Key::Up => Some("ArrowUp".to_string()),
        Key::Down => Some("ArrowDown".to_string()),
        Key::Left => Some("ArrowLeft".to_string()),
        Key::Right => Some("ArrowRight".to_string()),
        Key::Enter => Some("Enter".to_string()),
        Key::Escape => Some("Escape".to_string()),
        Key::Backspace => Some("Backspace".to_string()),
        Key::Tab => Some("Tab".to_string()),
        Key::Text(ref t) => Some(t.clone()),
        _ => None,
    };
    if let Some(k) = key_name {
        if script.call("onKey", [Data::String(k.clone())]).is_ok() {
            return true;
        }
        if script.fire("onKey", [Data::String(k)]) {
            return true;
        }
    }
    false
}

fn popout_view_slot(slot_idx: usize, s: &HostState, cx: &mut Cx<HostState>) -> El {
    cx.focus_ring(0.0, 0.0, Color::TRANSPARENT);
    let p = Palette::for_settings(&s.settings, cx.system_dark());
    let Some(slot) = &s.popouts[slot_idx] else {
        return el().w_full().h_full().fill(p.canvas);
    };
    col()
        .key(format!("popout-root-{slot_idx}"))
        .w_full()
        .h_full()
        .fill(p.canvas)
        .child(
            row()
                .key(format!("popout-titlebar-{slot_idx}"))
                .w_full()
                .h(TITLEBAR_H)
                .pl(84.0)
                .pr(16.0)
                .center_y()
                .window_drag()
                .child(text(slot.title.clone()).font(ty::CONTROL).color(p.ink))
                .child(el().grow(1.0)),
        )
        .child(el().w_full().h(0.5).fill(p.hairline))
        .child(el().w_full().grow(1.0).child(slot.script.view(cx)))
}

fn popout_view_0(s: &HostState, cx: &mut Cx<HostState>) -> El { popout_view_slot(0, s, cx) }
fn popout_view_1(s: &HostState, cx: &mut Cx<HostState>) -> El { popout_view_slot(1, s, cx) }
fn popout_view_2(s: &HostState, cx: &mut Cx<HostState>) -> El { popout_view_slot(2, s, cx) }
fn popout_view_3(s: &HostState, cx: &mut Cx<HostState>) -> El { popout_view_slot(3, s, cx) }

fn popout_key_slot(slot_idx: usize, s: &mut HostState, ev: &KeyEvent) -> bool {
    if let Some(slot) = &s.popouts[slot_idx] {
        return dispatch_script_key(&slot.script, ev);
    }
    false
}
fn popout_key_0(s: &mut HostState, ev: &KeyEvent, _: &mut Tx) -> bool { popout_key_slot(0, s, ev) }
fn popout_key_1(s: &mut HostState, ev: &KeyEvent, _: &mut Tx) -> bool { popout_key_slot(1, s, ev) }
fn popout_key_2(s: &mut HostState, ev: &KeyEvent, _: &mut Tx) -> bool { popout_key_slot(2, s, ev) }
fn popout_key_3(s: &mut HostState, ev: &KeyEvent, _: &mut Tx) -> bool { popout_key_slot(3, s, ev) }

fn permission_checklist_row(
    p: Palette,
    key: &str,
    glyph: &'static rune::Icon,
    title: &str,
    desc: &str,
    granted: bool,
    primary: bool,
    on_allow: impl Fn(&mut HostState, &mut Tx) + 'static,
) -> El {
    let control = if granted {
        row()
            .key(format!("{key}-allowed"))
            .h(28.0)
            .px(6.0)
            .gap(5.0)
            .center_y()
            .child(ui_icon(&icons::CHECK, p.live))
            .child(
                text("Allowed")
                    .font(ty::CONTROL)
                    .color(p.ink_secondary),
            )
    } else if primary {
        row()
            .key(format!("{key}-allow"))
            .role("button")
            .label(format!("Allow {title}"))
            .h(28.0)
            .px(12.0)
            .center()
            .radius(rad::CONTROL)
            .continuous_corners()
            .fill(p.primary_bg)
            .hover(p.primary_hover)
            .press(p.primary_hover)
            .on_press(on_allow)
            .child(text("Allow").font(ty::CONTROL).color(p.primary_ink))
    } else {
        row()
            .key(format!("{key}-allow"))
            .role("button")
            .label(format!("Allow {title}"))
            .h(28.0)
            .px(12.0)
            .center()
            .radius(rad::CONTROL)
            .continuous_corners()
            .fill(p.hover)
            .border_gradient(0.5, p.rim_top, p.rim_bottom)
            .hover(p.press)
            .press(p.press)
            .on_press(on_allow)
            .child(text("Allow").font(ty::CONTROL).color(p.ink))
    };

    row()
        .key(key)
        .w_full()
        .min_h(60.0)
        .px(16.0)
        .py(10.0)
        .gap(12.0)
        .center_y()
        .child(ui_icon(glyph, p.ink_secondary))
        .child(
            col()
                .key("copy")
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(text(title).font(ty::CONTROL).color(p.ink))
                .child(text(desc).font(ty::LABEL).color(p.ink_secondary).wrap()),
        )
        .child(control)
}

/// Hex-inspired permissions onboarding:
/// Heading sits outside the card; one clean 440pt raised checklist card with
/// Accessibility + Screen Recording rows separated by a hairline.
fn setup_view(s: &HostState, p: Palette) -> El {
    let ax_ok = s.perms.accessibility;
    let sr_ok = s.perms.screen_recording;

    let card = col()
        .key("setup-card")
        .w(440.0)
        .radius(rad::FRAME)
        .continuous_corners()
        .fill(p.surface)
        .border_gradient(0.5, p.rim_top, p.rim_bottom)
        .child(permission_checklist_row(
            p,
            "perm-ax",
            &icons::POINTER,
            "Accessibility",
            "Inspect any element and act across your Mac",
            ax_ok,
            !ax_ok,
            |s: &mut HostState, _tx: &mut Tx| {
                inspector::open_accessibility_settings();
                s.perms = inspector::check_permissions();
            },
        ))
        .child(
            el().key("perm-sep")
                .h(0.5)
                .mx(16.0)
                .fill(p.hairline),
        )
        .child(permission_checklist_row(
            p,
            "perm-sr",
            &icons::SCREEN,
            "Screen Recording",
            "See the active window when you ask for help",
            sr_ok,
            ax_ok && !sr_ok,
            |s: &mut HostState, _tx: &mut Tx| {
                inspector::request_screen_recording_prompt();
                inspector::open_screen_recording_settings();
                s.perms = inspector::check_permissions();
            },
        ));

    col()
        .key("setup-stage")
        .w_full()
        .h_full()
        .center()
        .pb(36.0)
        .gap(22.0)
        .child(
            col()
                .key("setup-head")
                .w(440.0)
                .center()
                .gap(6.0)
                .child(
                    text("Make World work everywhere")
                        .font(ty::DISPLAY)
                        .color(p.ink),
                )
                .child(
                    text("Grant macOS permissions so World can see and act across your apps.")
                        .font(ty::BODY)
                        .color(p.ink_secondary),
                ),
        )
        .child(card)
        .child(
            row()
                .key("setup-footer")
                .w(440.0)
                .px(4.0)
                .center_y()
                .justify_between()
                .child(
                    text("Updates automatically once enabled in System Settings")
                        .font(ty::LABEL)
                        .color(p.ink_tertiary),
                )
                .child(
                    row()
                        .key("setup-skip")
                        .role("button")
                        .label("Skip for now")
                        .px(10.0)
                        .py(5.0)
                        .radius(rad::CONTROL)
                        .continuous_corners()
                        .hover(p.hover)
                        .press(p.press)
                        .on_press(|s: &mut HostState, _tx: &mut Tx| {
                            s.perms_dismissed = true;
                        })
                        .child(
                            text("Not now")
                                .font(ty::CONTROL)
                                .color(p.ink_secondary),
                        ),
                ),
        )
}

/// Deadbolt / Darkline window geometry:
/// 48pt top band with macOS traffic lights centered at (16, 17).
const TITLEBAR_H: f32 = 48.0;
const TRAFFIC_LIGHTS: (f32, f32) = (16.0, 17.0);
const SIDEBAR_W: f32 = 208.0;

fn sidebar_rail(s: &HostState, p: Palette) -> El {
    let mut rail = col()
        .key("sidebar-rail")
        .w(SIDEBAR_W)
        .h_full()
        .px(10.0)
        .pb(10.0);

    // Top 48pt drag band — macOS traffic lights sit at (16, 17), dead center vertically
    rail = rail.child(el().key("sidebar-drag").w_full().h(TITLEBAR_H).window_drag());

    // Quick Jump / Ask trigger (Deadbolt / Anomaly Studio sidebar pill)
    rail = rail.child(
        row()
            .key("sidebar-cmdk")
            .role("button")
            .label("Command Palette")
            .w_full()
            .h(32.0)
            .px(10.0)
            .mb(14.0)
            .center_y()
            .radius(rad::ROW)
            .continuous_corners()
            .fill(p.surface)
            .hover(p.hover)
            .press(p.press)
            .border_gradient(0.5, p.rim_top, p.rim_bottom)
            .on_press(|s: &mut HostState, _tx: &mut Tx| {
                if let Some(l) = &s.launcher {
                    let apps = s.snap.apps.clone();
                    let settings = s.settings.clone();
                    l.update(move |p, _| {
                        p.apps = apps;
                        p.settings = settings;
                        p.query.clear();
                        p.picked = 0;
                    });
                    place_palette_centered(l, s.self_handle.as_ref(), &s.window_rect);
                    l.open();
                }
            })
            .gap(7.0)
            .child(ui_icon(&icons::SEARCH, p.ink_tertiary))
            .child(text("Ask or jump…").font(ty::LABEL).color(p.ink_tertiary))
            .child(el().grow(1.0))
            .child(shortcut_badge(p, &[&icons::COMMAND], Some("K"))),
    );

    // Home nav row
    let on_home = s.active_app.is_none() && !s.show_settings && !s.show_displays;
    rail = rail.child(
        row()
            .key("nav-home")
            .role("button")
            .label("Home")
            .w_full()
            .h(32.0)
            .px(10.0)
            .mb(2.0)
            .gap(9.0)
            .center_y()
            .radius(rad::ROW)
            .continuous_corners()
            .fill(if on_home { p.press } else { Color::TRANSPARENT })
            .hover(if on_home { p.press } else { p.hover })
            .on_press(|s: &mut HostState, _tx: &mut Tx| {
                s.active_app = None;
                s.show_settings = false;
                s.show_displays = false;
                s.script = None;
                s.script_dir = None;
                s.status_note = None;
                s.home_prompt.focused = true;
            })
            .child(ui_icon(&icons::HOME, if on_home { p.ink } else { p.ink_secondary }))
            .child(
                text("Home")
                    .font(ty::CONTROL)
                    .color(if on_home { p.ink } else { p.ink_secondary }),
            ),
    );

    // Displays nav row
    let on_displays = s.show_displays && !s.show_settings;
    let disp_count = s.snap.displays.len();
    let mut disp_nav = row()
        .key("nav-displays")
        .role("button")
        .label("Displays")
        .w_full()
        .h(32.0)
        .px(10.0)
        .gap(9.0)
        .center_y()
        .radius(rad::ROW)
        .continuous_corners()
        .fill(if on_displays { p.press } else { Color::TRANSPARENT })
        .hover(if on_displays { p.press } else { p.hover })
        .on_press(|s: &mut HostState, _tx: &mut Tx| {
            s.active_app = None;
            s.show_settings = false;
            s.show_displays = true;
            s.script = None;
            s.script_dir = None;
            if s.selected_display.is_none() {
                s.selected_display = s.snap.displays.first().map(|d| d.id.clone());
            }
        })
        .child(ui_icon(&icons::SCREEN, if on_displays { p.ink } else { p.ink_secondary }))
        .child(
            text("Displays")
                .font(ty::CONTROL)
                .color(if on_displays { p.ink } else { p.ink_secondary }),
        )
        .child(el().grow(1.0));
    if disp_count > 0 {
        let any_human = s.snap.displays.iter().any(|d| d.control == "human");
        disp_nav = disp_nav.child(
            row()
                .center_y()
                .gap(5.0)
                .child(
                    el().size(5.0, 5.0)
                        .radius(3.0)
                        .fill(if any_human { p.pending } else { p.live }),
                )
                .child(text(disp_count.to_string()).font(ty::MONO).color(p.ink_tertiary)),
        );
    }
    rail = rail.child(disp_nav);

    // Spaces section
    if !s.snap.apps.is_empty() {
        rail = rail.child(
            row()
                .w_full()
                .px(10.0)
                .pt(16.0)
                .pb(6.0)
                .child(text("SPACES").font(ty::SECTION).color(p.ink_tertiary)),
        );

        let mut list = col().key("sidebar-spaces").w_full().gap(2.0);
        for app in s.snap.apps.iter().take(12) {
            let active = !s.show_settings && !s.show_displays && s.active_app.as_deref() == Some(app.id.as_str());
            let id = app.id.clone();
            let title = app.title.clone();
            list = list.child(
                row()
                    .key(format!("nav-space-{}", app.id))
                    .role("button")
                    .label(&title)
                    .w_full()
                    .h(32.0)
                    .px(10.0)
                    .gap(8.0)
                    .center_y()
                    .radius(rad::ROW)
                    .continuous_corners()
                    .fill(if active { p.press } else { Color::TRANSPARENT })
                    .hover(if active { p.press } else { p.hover })
                    .on_press(move |s: &mut HostState, _tx: &mut Tx| {
                        s.show_displays = false;
                        s.open_app(&id);
                    })
                    .child(ui_icon(
                        icons::space_icon(&app.id),
                        if active { p.ink } else { p.ink_secondary },
                    ))
                    .child(
                        text(title)
                            .font(ty::CONTROL)
                            .color(if active { p.ink } else { p.ink_secondary }),
                    ),
            );
        }
        rail = rail.child(list);
    }

    rail = rail.child(el().grow(1.0));

    // "What's new" — only shown on first open after an update
    if s.show_whats_new {
        rail = rail.child(
            row()
                .key("nav-whats-new")
                .role("button")
                .label("What's new")
                .w_full()
                .h(32.0)
                .px(10.0)
                .mb(2.0)
                .gap(9.0)
                .center_y()
                .radius(rad::ROW)
                .continuous_corners()
                .fill(Color::TRANSPARENT)
                .hover(p.hover)
                .on_press(|s: &mut HostState, _tx: &mut Tx| {
                    s.show_whats_new = false;
                    open_url_detached(updater::CHANGELOG_URL);
                })
                .child(ui_icon(&icons::SPARKLES, p.accent))
                .child(text("What's new").font(ty::CONTROL).color(p.ink)),
        );
    }

    // "Restart to update" — only shown when a newer release is available or installing
    match &s.update_phase {
        updater::UpdatePhase::Available(ver) => {
            let target = ver.clone();
            rail = rail.child(
                row()
                    .key("nav-restart-update")
                    .role("button")
                    .label("Restart to update")
                    .w_full()
                    .h(32.0)
                    .px(10.0)
                    .mb(4.0)
                    .gap(9.0)
                    .center_y()
                    .radius(rad::ROW)
                    .continuous_corners()
                    .fill(p.press)
                    .hover(p.hover)
                    .on_press(move |s: &mut HostState, _tx: &mut Tx| {
                        let v = target.clone();
                        s.update_phase = updater::UpdatePhase::Installing(v.clone());
                        if let Some(handle) = s.self_handle.clone() {
                            std::thread::spawn(move || {
                                if let Err(err) = updater::install_update_and_restart(&v) {
                                    handle.update(move |h, _| {
                                        h.update_phase = updater::UpdatePhase::Failed(err);
                                    });
                                }
                            });
                        }
                    })
                    .child(ui_icon(&icons::DOWNLOAD, p.accent))
                    .child(text("Restart to update").font(ty::CONTROL).color(p.accent)),
            );
        }
        updater::UpdatePhase::Installing(_) => {
            rail = rail.child(
                row()
                    .key("nav-updating")
                    .w_full()
                    .h(32.0)
                    .px(10.0)
                    .mb(4.0)
                    .gap(9.0)
                    .center_y()
                    .radius(rad::ROW)
                    .continuous_corners()
                    .fill(p.press)
                    .child(ui_icon(&icons::DOWNLOAD, p.accent))
                    .child(text("Updating…").font(ty::CONTROL).color(p.accent)),
            );
        }
        _ => {}
    }

    // Settings nav row
    let on_settings = s.show_settings;
    rail = rail.child(
        row()
            .key("nav-settings")
            .role("button")
            .label("Settings")
            .w_full()
            .h(32.0)
            .px(10.0)
            .mb(4.0)
            .gap(9.0)
            .center_y()
            .radius(rad::ROW)
            .continuous_corners()
            .fill(if on_settings { p.press } else { Color::TRANSPARENT })
            .hover(if on_settings { p.press } else { p.hover })
            .on_press(|s: &mut HostState, _tx: &mut Tx| {
                s.show_settings = true;
            })
            .child(ui_icon(
                &icons::SETTINGS,
                if on_settings { p.ink } else { p.ink_secondary },
            ))
            .child(
                text("Settings")
                    .font(ty::CONTROL)
                    .color(if on_settings { p.ink } else { p.ink_secondary }),
            )
            .child(el().grow(1.0))
            .child(shortcut_badge(p, &[&icons::COMMAND], Some(","))),
    );

    // Quiet footer: OS-wide inspector hint aligned with the nav rows above
    rail = rail.child(
        row()
            .w_full()
            .h(32.0)
            .px(10.0)
            .center_y()
            .gap(9.0)
            .child(ui_icon(&icons::INSPECT, p.ink_tertiary))
            .child(text("Inspect").font(ty::CONTROL).color(p.ink_tertiary))
            .child(el().grow(1.0))
            .child(shortcut_badge(
                p,
                &[&icons::OPTION, &icons::SHIFT],
                Some("Click"),
            )),
    );

    rail
}

/// Deadbolt / Darkline SplitView shell: deep left rail (208pt) with traffic lights
/// centered in the 48pt band, beside a raised rounded content panel with top-lit 0.5pt rim.
fn header_icon_btn(
    p: Palette,
    key: &str,
    label: &str,
    ic: &'static rune::Icon,
    on_press: impl Fn(&mut HostState, &mut Tx) + 'static,
) -> El {
    row()
        .key(key)
        .role("button")
        .label(label)
        .w(28.0)
        .h(28.0)
        .center()
        .radius(rad::ROW)
        .continuous_corners()
        .fill(Color::TRANSPARENT)
        .hover(p.hover)
        .press(p.press)
        .on_press(on_press)
        .child(ui_icon(ic, p.ink_secondary))
}

fn host_view(s: &HostState, cx: &mut Cx<HostState>) -> El {
    cx.focus_ring(0.0, 0.0, Color::TRANSPARENT);
    let p = Palette::for_settings(&s.settings, cx.system_dark());
    let collapsed = s.settings.sidebar_collapsed;

    if !s.perms.all_granted() && !s.perms_dismissed {
        return col()
            .key("setup-shell")
            .w_full()
            .h_full()
            .fill(p.canvas)
            .child(el().w_full().h(TITLEBAR_H).window_drag())
            .child(el().w_full().grow(1.0).child(setup_view(s, p)));
    }

    let header_left_pad = if collapsed { 82.0 } else { 12.0 };
    let sidebar_btn = header_icon_btn(
        p,
        "toggle-sidebar-btn",
        if collapsed { "Show Sidebar" } else { "Hide Sidebar" },
        &icons::SIDEBAR,
        |s: &mut HostState, _| {
            s.settings.sidebar_collapsed = !s.settings.sidebar_collapsed;
            s.settings.save();
        },
    );

    let content_body = if s.show_settings {
        col()
            .key("settings-panel-body")
            .w_full()
            .h_full()
            .child(
                row()
                    .key("settings-panel-header")
                    .w_full()
                    .h(if collapsed { TITLEBAR_H } else { 40.0 })
                    .pl(header_left_pad)
                    .pr(14.0)
                    .gap(8.0)
                    .center_y()
                    .window_drag()
                    .child(sidebar_btn)
                    .child(text("Settings").font(ty::CONTROL).color(p.ink))
                    .child(el().grow(1.0)),
            )
            .child(el().w_full().h(0.5).fill(p.hairline))
            .child(el().w_full().grow(1.0).child(settings_view(s, p)))
    } else if s.show_displays {
        col()
            .key("displays-panel-body")
            .w_full()
            .h_full()
            .child(
                row()
                    .key("displays-panel-header")
                    .w_full()
                    .h(if collapsed { TITLEBAR_H } else { 40.0 })
                    .pl(header_left_pad)
                    .pr(14.0)
                    .gap(8.0)
                    .center_y()
                    .window_drag()
                    .child(sidebar_btn)
                    .child(text("Displays").font(ty::CONTROL).color(p.ink))
                    .child(el().grow(1.0)),
            )
            .child(el().w_full().h(0.5).fill(p.hairline))
            .child(el().w_full().grow(1.0).child(displays_ui::displays_panel_view(s, p)))
    } else if let Some(script) = &s.script {
        let active_id = s.active_app.clone().unwrap_or_default();
        let active_title = s
            .active_app
            .as_ref()
            .and_then(|id| s.snap.apps.iter().find(|a| &a.id == id))
            .map(|a| a.title.clone())
            .unwrap_or_else(|| "Space".to_string());

        col()
            .key("app-panel-body")
            .w_full()
            .h_full()
            .child(
                row()
                    .key("app-panel-header")
                    .w_full()
                    .h(if collapsed { TITLEBAR_H } else { 40.0 })
                    .pl(header_left_pad)
                    .pr(12.0)
                    .gap(8.0)
                    .center_y()
                    .window_drag()
                    .child(sidebar_btn)
                    .child(text(active_title).font(ty::CONTROL).color(p.ink))
                    .child(el().grow(1.0))
                    .child(header_icon_btn(
                        p,
                        "popout-space-btn",
                        "Open in New Window",
                        &icons::EXTERNAL_WINDOW,
                        move |s: &mut HostState, tx: &mut Tx| {
                            s.open_app_window(&active_id, tx);
                        },
                    )),
            )
            .child(el().w_full().h(0.5).fill(p.hairline))
            .child(el().w_full().grow(1.0).child(script.view(cx)))
    } else if let Some(app_id) = &s.active_app {
        let url = format!("http://127.0.0.1:{}/apps/{}/", daemon::BRIDGE_PORT, app_id);
        let title = s
            .snap
            .apps
            .iter()
            .find(|a| &a.id == app_id)
            .map(|a| a.title.clone())
            .unwrap_or_else(|| app_id.clone());
        centered_stage(p, "html-app-stage")
            .child(
                col()
                    .center()
                    .gap(14.0)
                    .child(text(title).font(ty::DISPLAY).color(p.ink))
                    .child(primary_button(
                        p,
                        "open-browser-btn",
                        "Open in Browser",
                        move |_: &mut HostState, _| open_url_detached(&url),
                    )),
            )
    } else {
        // Quiet, intentional Home inside the raised panel
        let has_prompt = !s.home_prompt.text.trim().is_empty();
        let capsule = row()
            .key("home-capsule")
            .w(480.0)
            .h(46.0)
            .pl(16.0)
            .pr(7.0)
            .center_y()
            .gap(8.0)
            .radius(rad::FRAME)
            .continuous_corners()
            .fill(p.surface)
            .border_gradient(0.5, p.rim_top, p.rim_bottom)
            .child(
                text_input(&s.home_prompt, ty::INPUT)
                    .key("home-prompt-input")
                    .label("Ask anything")
                    .single_line()
                    .grow(1.0)
                    .color(p.ink)
                    .placeholder("Ask anything…", p.ink_tertiary)
                    .on_edit(|s: &mut HostState| &mut s.home_prompt)
                    .on_submit(|s: &mut HostState, _| {
                        s.submit_home_ask();
                    }),
            )
            .child(send_orb(p, "home-send", has_prompt, |s: &mut HostState, _| {
                s.submit_home_ask();
            }));

        let mut home = col()
            .key("home-column")
            .center()
            .gap(18.0)
            .child(orbital_mark(34.0, p.dark))
            .child(capsule);

        if let Some(note) = &s.status_note {
            home = home.child(text(note.clone()).font(ty::LABEL).color(p.ink_tertiary));
        }

        col()
            .key("home-panel-body")
            .w_full()
            .h_full()
            .child(
                row()
                    .w_full()
                    .h(if collapsed { TITLEBAR_H } else { 40.0 })
                    .pl(header_left_pad)
                    .pr(12.0)
                    .center_y()
                    .window_drag()
                    .child(sidebar_btn)
                    .child(el().grow(1.0)),
            )
            .child(
                col()
                    .w_full()
                    .grow(1.0)
                    .pb(36.0)
                    .center()
                    .child(home),
            )
    };

    if collapsed {
        return el()
            .key("world-full-shell")
            .w_full()
            .h_full()
            .fill(p.canvas)
            .on_screen_layout(|s: &mut HostState, rect| {
                if let Ok(mut g) = s.window_rect.lock() {
                    *g = Some(rect);
                }
            })
            .child(content_body);
    }

    row()
        .key("world-split-shell")
        .w_full()
        .h_full()
        .fill(p.bg_deep)
        .on_screen_layout(|s: &mut HostState, rect| {
            if let Ok(mut g) = s.window_rect.lock() {
                *g = Some(rect);
            }
        })
        .child(sidebar_rail(s, p))
        .child(
            el().key("panel-well")
                .grow(1.0)
                .min_w(0.0)
                .h_full()
                .pt(8.0)
                .pr(8.0)
                .pb(8.0)
                .child(raised_panel(p, "content-panel", content_body)),
        )
}

fn main() {
    let headless = std::env::args().any(|a| {
        matches!(
            a.as_str(),
            "--snap"
                | "--tree"
                | "--script"
                | "--list-scenes"
                | "--list-windows"
                | "--trace"
                | "--strip"
                | "--video"
                | "--html"
                | "--desktop"
        )
    });

    let initial_overlay = user_config::load_user_script();
    let mut initial_settings = AppSettings::load();
    user_config::apply_overlay(&mut initial_settings, &initial_overlay);
    let supervisor = if !headless {
        Some(Arc::new(DaemonSupervisor::start_if_needed(
            initial_settings.tailscale_enabled,
        )))
    } else {
        None
    };

    let tray_slot: Arc<Mutex<Option<Tray>>> = Arc::new(Mutex::new(None));

    rune::run_windows(move |displays| {
        let displays_snapshot = displays.to_vec();
        let host_spec = AppSpec::<HostState> {
            setup: Some(|s, w| {
                s.waker = Some(w.clone());
                if let Some(script) = &s.script {
                    script.set_waker(w);
                }
            }),
            poll: Some(|s, now, tx| {
                let mut dirty = false;
                if let Some(script) = &s.script {
                    dirty |= script.poll(now, tx);
                }
                for slot in s.popouts.iter().flatten() {
                    dirty |= slot.script.poll(now, tx);
                }
                dirty
            }),
            on_key: Some(|s, ev, tx| {
                if user_config::matches_key_event(ev, &s.settings.shortcut_palette_local) {
                    if let Some(pal) = &s.launcher {
                        let apps = s.snap.apps.clone();
                        let commands = s.user_overlay.commands.clone();
                        let settings = s.settings.clone();
                        pal.update(move |p, _| {
                            p.apps = apps;
                            p.commands = commands;
                            p.settings = settings;
                            p.query.clear();
                            p.picked = 0;
                        });
                        place_palette_centered(pal, s.self_handle.as_ref(), &s.window_rect);
                        pal.open();
                        return true;
                    }
                }
                if user_config::matches_key_event(ev, &s.settings.shortcut_toggle_sidebar) {
                    s.settings.sidebar_collapsed = !s.settings.sidebar_collapsed;
                    s.settings.save();
                    return true;
                }
                if user_config::matches_key_event(ev, &s.settings.shortcut_settings) {
                    s.show_settings = !s.show_settings;
                    return true;
                }
                if user_config::matches_key_event(ev, &s.settings.shortcut_new_window) {
                    if let Some(id) = s.active_app.clone() {
                        s.open_app_window(&id, tx);
                        return true;
                    }
                }
                if !s.show_settings {
                    if let Some(script) = &s.script {
                        if dispatch_script_key(script, ev) {
                            return true;
                        }
                    }
                }
                false
            }),
            ..AppSpec::new("World", (980.0, 680.0), HostState::new, host_view)
        };

        let initial_cs = match initial_settings.appearance {
            AppearanceMode::System => ColorScheme::System,
            AppearanceMode::Dark => ColorScheme::Dark,
            AppearanceMode::Light => ColorScheme::Light,
        };
        let mut host_app = App::new(host_spec)
            .titlebar(Titlebar::new(TITLEBAR_H).traffic_lights(TRAFFIC_LIGHTS.0, TRAFFIC_LIGHTS.1))
            .color_scheme(initial_cs)
            .keep_running();
        let host_handle = host_app.handle();

        let approval_overlay: OverlayHandle<ApprovalOverlayState> = host_app.overlay(
            OverlaySpec::new("world-approval-gate", (356.0, 134.0), approval_overlay_view)
                .edge(ScreenEdge::Top)
                .margin(14.0)
                .align(Align::End)
                .inset(14.0)
                .interactive(true),
            ApprovalOverlayState {
                items: Vec::new(),
                host: host_handle.clone(),
            },
        );

        let inspect_ring: OverlayHandle<InspectRingState> = host_app.overlay(
            OverlaySpec::new("world-inspect-ring", (120.0, 40.0), inspect_ring_view)
                .interactive(false),
            InspectRingState { visible: false },
        );

        let pip_overlay: OverlayHandle<displays_ui::DisplayPipState> = host_app.overlay(
            OverlaySpec::new("world-display-pip", (400.0, 278.0), displays_ui::display_pip_view)
                .edge(ScreenEdge::Bottom)
                .margin(16.0)
                .align(Align::End)
                .inset(16.0)
                .interactive(true),
            displays_ui::DisplayPipState {
                settings: initial_settings.clone(),
                ..Default::default()
            },
        );

        let inspect_spec = AppSpec::new(
            "World Inspector",
            (340.0, 48.0),
            || unreachable!(),
            inspect_hud_view,
        );
        let inspect_app = App::new(inspect_spec).windowless();
        let inspect_handle = inspect_app.handle();
        let me_for_insp = inspect_handle.clone();
        let host_for_insp = host_handle.clone();
        let ring_for_insp = inspect_ring.clone();

        let inspect_app = inspect_app
            .init(move || {
                let mut prompt = TextEdit::new("");
                prompt.focused = true;
                InspectHudState {
                    target: inspector::InspectTarget::default(),
                    prompt,
                    sending: false,
                    last_error: None,
                    me: me_for_insp.clone(),
                    host: host_for_insp.clone(),
                    ring: ring_for_insp.clone(),
                }
            })
            .on_focus(|s, focused, tx| {
                if !focused {
                    s.ring.hide();
                    tx.close_window();
                }
            });

        let palette_spec = AppSpec::new(
            "World Palette",
            (460.0, 140.0),
            || unreachable!(),
            palette_view,
        );
        let shared_host_rect: Arc<Mutex<Option<[f32; 4]>>> = Arc::new(Mutex::new(None));
        let palette_app = App::new(palette_spec)
            .windowless()
            .fit_content_height()
            .color_scheme(initial_cs);
        let palette_handle = palette_app.handle();
        let host_for_pal = host_handle.clone();
        let me_for_pal = palette_handle.clone();
        let rect_for_pal = shared_host_rect.clone();
        let settings_for_pal = initial_settings.clone();
        let commands_for_pal = initial_overlay.commands.clone();
        let accel_palette = user_config::to_rune_accelerator(&initial_settings.shortcut_palette);
        let accel_summon = user_config::to_rune_accelerator(&initial_settings.shortcut_summon);

        fn summon_palette_global(s: &mut PaletteState, tx: &mut Tx) {
            s.query.clear();
            s.query.focused = true;
            s.picked = 0;
            let ov = user_config::load_user_script();
            let mut st = AppSettings::load();
            user_config::apply_overlay(&mut st, &ov);
            s.settings = st;
            s.commands = ov.commands;
            place_palette_centered(&s.me, Some(&s.host), &s.host_rect);
            if let Some(token) = tx.activation_token() {
                s.me.activate(token);
            } else {
                s.me.open();
            }
        }

        let palette_app = palette_app
            .init(move || {
                let mut query = TextEdit::new("");
                query.focused = true;
                PaletteState {
                    query,
                    picked: 0,
                    apps: daemon::fetch_snapshot().apps,
                    commands: commands_for_pal.clone(),
                    settings: settings_for_pal.clone(),
                    host_rect: rect_for_pal.clone(),
                    me: me_for_pal.clone(),
                    host: host_for_pal.clone(),
                }
            })
            .global_shortcut(&accel_palette, summon_palette_global)
            .global_shortcut(&accel_summon, summon_palette_global)
            .on_focus(|_, focused, tx| {
                if !focused {
                    tx.close_window();
                }
            });

        let pal_for_host = palette_handle.clone();
        let self_for_host = host_handle.clone();
        let sup_for_host = supervisor.clone();
        let rect_for_host = shared_host_rect.clone();
        let pip_for_host = pip_overlay.clone();
        host_handle.update(move |h, _| {
            h.launcher = Some(pal_for_host);
            h.self_handle = Some(self_for_host);
            h.supervisor = sup_for_host;
            h.window_rect = rect_for_host;
            h.pip_overlay = Some(pip_for_host);
        });

        if !headless {
            let insp_hud = inspect_handle.clone();
            let insp_ring = inspect_ring.clone();
            let insp_displays = displays_snapshot.clone();
            let global_inspector = Arc::new(inspector::GlobalInspector::start(move |ev| match ev {
                inspector::InspectEvent::Hover { frame, label: _ } => {
                    if let Some((fx, fy, fw, fh)) = frame {
                        if fw >= 4.0 && fh >= 4.0 {
                            insp_ring.set_display(DisplayTarget::Primary);
                            insp_ring.set_placement(Some(OverlayPlacement::Rect {
                                x: fx - 2.0,
                                y: fy - 2.0,
                                width: fw + 4.0,
                                height: fh + 4.0,
                            }));
                            insp_ring.update(|r, _| r.visible = true);
                            insp_ring.show();
                        }
                    }
                }
                inspector::InspectEvent::Clear => {
                    insp_ring.update(|r, _| r.visible = false);
                    insp_ring.hide();
                }
                inspector::InspectEvent::Select(target) => {
                    let (hx, hy, hw, hh) = clamp_hud_rect(&target, &insp_displays);
                    if let Some((fx, fy, fw, fh)) = target.frame {
                        if fw >= 4.0 && fh >= 4.0 {
                            insp_ring.set_display(DisplayTarget::Primary);
                            insp_ring.set_placement(Some(OverlayPlacement::Rect {
                                x: fx - 2.0,
                                y: fy - 2.0,
                                width: fw + 4.0,
                                height: fh + 4.0,
                            }));
                            insp_ring.update(|r, _| r.visible = true);
                            insp_ring.show();
                        }
                    }
                    insp_hud.place(
                        DisplayTarget::Primary,
                        OverlayPlacement::Rect {
                            x: hx,
                            y: hy,
                            width: hw,
                            height: hh,
                        },
                    );
                    insp_hud.update(move |st, _| {
                        st.target = target;
                        st.prompt.clear();
                        st.prompt.focused = true;
                        st.sending = false;
                        st.last_error = None;
                    });
                    insp_hud.open();
                }
            }));

            // Background update check on launch (uses 6h cache, never blocks UI)
            let upd_host = host_handle.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(2));
                let phase = updater::check_for_update(false);
                upd_host.update(move |h, _| {
                    if matches!(h.update_phase, updater::UpdatePhase::Idle) {
                        h.update_phase = phase;
                    }
                });
            });

            let poll_host = host_handle.clone();
            let poll_pal = palette_handle.clone();
            let poll_overlay = approval_overlay.clone();
            let poll_pip = pip_overlay.clone();
            let poll_tray = tray_slot.clone();
            let poll_insp = global_inspector.clone();
            let active_display_id: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
            let stream_disp_id = active_display_id.clone();
            let stream_host = host_handle.clone();
            let stream_pip = pip_overlay.clone();
            // Dedicated ~8 FPS display frame streamer (decoupled from the 1s snapshot/tray poll)
            std::thread::spawn(move || loop {
                let target_id = stream_disp_id.lock().ok().and_then(|g| g.clone());
                if let Some(did) = target_id {
                    let started = std::time::Instant::now();
                    if let Some((w, h, rgba)) = daemon::fetch_display_frame_rgba(&did) {
                        let px = Pixels::from_rgba(w, h, rgba);
                        let px_pip = px.clone();
                        stream_host.update(move |h, _| {
                            h.display_frame = Some(px);
                        });
                        stream_pip.update(move |pip, _| {
                            pip.frame = Some(px_pip);
                        });
                    }
                    let elapsed = started.elapsed();
                    if elapsed < Duration::from_millis(120) {
                        std::thread::sleep(Duration::from_millis(120) - elapsed);
                    }
                } else {
                    std::thread::sleep(Duration::from_millis(350));
                }
            });

            let overlay_shown = Arc::new(AtomicBool::new(false));
            std::thread::spawn(move || loop {
                let snap = daemon::fetch_snapshot();
                let perms = inspector::check_permissions();
                let has_approvals = !snap.pending_approvals.is_empty();
                let approvals = snap.pending_approvals.clone();
                let apps_for_tray = snap.apps.clone();
                let apps_for_pal = snap.apps.clone();
                let active_display = snap.displays.first().cloned();
                if let Ok(mut g) = active_display_id.lock() {
                    *g = active_display.as_ref().map(|d| d.id.clone());
                }

                poll_host.update(move |h, _| {
                    if let Some((kind, since)) = h.daemon_transition {
                        let elapsed = since.elapsed().as_secs_f32();
                        let ts_is_on = snap.tailscale_ip.is_some()
                            || snap.tailscale_url.is_some()
                            || snap.tailscale_auth_url.is_some()
                            || snap.tailscale_mode.is_some();
                        let done = match kind {
                            DaemonTransition::Starting => snap.online || elapsed > 15.0,
                            DaemonTransition::Stopping => !snap.online || elapsed > 8.0,
                            DaemonTransition::SwitchingTailscale {
                                old_pid,
                                target_enabled,
                            } => {
                                let new_daemon = snap.online
                                    && (old_pid == 0 || snap.pid != old_pid)
                                    && (ts_is_on == target_enabled);
                                new_daemon || elapsed > 15.0
                            }
                        };
                        if done {
                            h.daemon_transition = None;
                        }
                    }
                    if h.selected_display.is_none() {
                        h.selected_display = snap.displays.first().map(|d| d.id.clone());
                    }
                    if snap.displays.is_empty() {
                        h.display_frame = None;
                    }
                    h.snap = snap;
                    h.perms = perms;
                });

                poll_pip.update(move |pip, _| {
                    let clear = active_display.is_none();
                    pip.display = active_display;
                    if clear {
                        pip.frame = None;
                    }
                });

                poll_pal.update(move |p, _| {
                    p.apps = apps_for_pal;
                });

                poll_overlay.update(move |o, _| {
                    o.items = approvals;
                });

                let was_shown = overlay_shown.swap(has_approvals, Ordering::Relaxed);
                if has_approvals && !was_shown {
                    poll_overlay.show();
                } else if !has_approvals && was_shown {
                    poll_overlay.hide();
                }

                if let Ok(guard) = poll_tray.lock() {
                    if let Some(tray) = guard.as_ref() {
                        tray.set_menu(build_tray_menu(&apps_for_tray, poll_insp.is_enabled()));
                    }
                }

                std::thread::sleep(Duration::from_secs(1));
            });

            let tray_host = host_handle.clone();
            let tray_pal = palette_handle.clone();
            let tray_sup = supervisor.clone();
            let tray_insp = global_inspector.clone();
            let tray_slot_cb = tray_slot.clone();
            let spec = TraySpec::new("dev.world.app", "World", tray_icon())
                .tooltip("World")
                .menu(build_tray_menu(&[], true));
            match Tray::new(spec, move |event| match event {
                TrayEvent::Activate { token } => {
                    if let Some(token) = token {
                        tray_host.activate(token);
                    } else {
                        tray_host.open();
                    }
                }
                TrayEvent::Menu(id) => match id.as_str() {
                    "open" => tray_host.open(),
                    "palette" => tray_pal.open(),
                    "toggle_inspector" => {
                        let on = tray_insp.toggle();
                        if let Ok(guard) = tray_slot_cb.lock() {
                            if let Some(tray) = guard.as_ref() {
                                let apps = daemon::fetch_snapshot().apps;
                                tray.set_menu(build_tray_menu(&apps, on));
                            }
                        }
                    }
                    "restart" => {
                        if let Some(sup) = &tray_sup {
                            let sup = sup.clone();
                            let ts = AppSettings::load().tailscale_enabled;
                            std::thread::spawn(move || sup.restart(ts));
                        }
                    }
                    "quit" => tray_host.quit(),
                    other if other.starts_with("app:") => {
                        let app_id = other.trim_start_matches("app:").to_string();
                        tray_host.update(move |h, _| h.open_app(&app_id));
                        tray_host.open();
                    }
                    _ => {}
                },
                _ => {}
            }) {
                Ok(tray) => {
                    if let Ok(mut guard) = tray_slot.lock() {
                        *guard = Some(tray);
                    }
                }
                Err(e) => eprintln!("world-app: tray unavailable: {e}"),
            }
        }

        let palette_options = if cfg!(target_os = "macos") {
            WindowOptions::launcher_panel()
                .min_size((460.0, 48.0))
                .macos(|m| m.corner_radius(rad::FRAME))
        } else {
            WindowOptions::default()
                .visible(false)
                .borderless(true)
                .transparent(true)
                .resizable(false)
                .min_size((460.0, 48.0))
        };

        let inspect_options = if cfg!(target_os = "macos") {
            WindowOptions::launcher_panel().macos(|m| m.corner_radius(rad::FRAME))
        } else {
            WindowOptions::default()
                .visible(false)
                .borderless(true)
                .transparent(true)
                .resizable(false)
                .min_size((320.0, 48.0))
        };

        let windows: Vec<rune::AnyWindowSpec> = vec![
            WindowSpec::from_app("world", host_app)
                .options(WindowOptions::default().min_size((560.0, 420.0)))
                .into(),
            WindowSpec::from_app("palette", palette_app)
                .options(palette_options)
                .into(),
            WindowSpec::from_app("inspector", inspect_app)
                .options(inspect_options)
                .into(),
        ];
        windows
    });
}
