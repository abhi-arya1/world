mod daemon;
mod inspector;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use daemon::{ApprovalItem, DaemonSnapshot, DaemonSupervisor, WorldAppEntry};
use rune::tok::{self, radius, space, type_};
use rune::{
    Align, App, AppHandle, AppSpec, Color, Cx, DisplayTarget, El, Key, KeyEvent, OverlayHandle,
    OverlayPlacement, OverlaySpec, ScreenEdge, TextEdit, Tray, TrayEvent, TrayIcon, TrayItem,
    TraySpec, Tx, Waker, WindowOptions, WindowSpec, col, el, row, text, text_input,
};
use rune_psychoscript::{Data, LogLevel, Script, ScriptOptions, Sources, Val};

struct HostState {
    snap: DaemonSnapshot,
    active_app: Option<String>,
    script: Option<Script>,
    script_dir: Option<PathBuf>,
    waker: Option<Waker>,
    launcher: Option<AppHandle<PaletteState>>,
    status_note: Option<String>,
}

fn json_to_data(v: &serde_json::Value) -> Data {
    match v {
        serde_json::Value::Null => Data::Nil,
        serde_json::Value::Bool(b) => Data::Bool(*b),
        serde_json::Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Data::Integer(i)
            } else {
                Data::Number(n.as_f64().unwrap_or(0.0))
            }
        }
        serde_json::Value::String(s) => Data::String(s.clone()),
        serde_json::Value::Array(arr) => Data::List(arr.iter().map(json_to_data).collect()),
        serde_json::Value::Object(map) => Data::Map(
            map.iter()
                .map(|(k, v)| (k.clone(), json_to_data(v)))
                .collect(),
        ),
    }
}

fn data_to_json(d: &Data) -> serde_json::Value {
    match d {
        Data::Nil => serde_json::Value::Null,
        Data::Bool(b) => serde_json::Value::Bool(*b),
        Data::Integer(i) => serde_json::Value::Number((*i).into()),
        Data::Number(f) => serde_json::Number::from_f64(*f)
            .map(serde_json::Value::Number)
            .unwrap_or(serde_json::Value::Null),
        Data::String(s) => serde_json::Value::String(s.clone()),
        Data::List(arr) => serde_json::Value::Array(arr.iter().map(data_to_json).collect()),
        Data::Map(pairs) => {
            let mut m = serde_json::Map::new();
            for (k, v) in pairs {
                m.insert(k.clone(), data_to_json(v));
            }
            serde_json::Value::Object(m)
        }
        _ => serde_json::Value::Null,
    }
}

fn world_script_options(app_id: String) -> ScriptOptions {
    let id_log = app_id.clone();
    let id_setup = app_id;
    ScriptOptions::new()
        .on_log(move |level: LogLevel, line: &str| {
            eprintln!("world-app [{id_log}] {level:?}: {line}");
        })
        .setup(move |host| {
            let app_id_get = id_setup.clone();
            let app_id_set = id_setup.clone();
            let app_id_ask = id_setup.clone();
            let app_id_apr = id_setup.clone();
            let ctx = host.ctx();

            let get_state = ctx.async_fn("getState", move |_ctx, _args, done| {
                let path = format!("/state/{app_id_get}");
                std::thread::spawn(move || {
                    let data = daemon::http_get(&path)
                        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
                        .map(|v| {
                            let inner = v.get("state").unwrap_or(&v);
                            json_to_data(inner)
                        })
                        .unwrap_or(Data::Nil);
                    done.complete(data);
                });
                Ok(())
            });

            let set_state = ctx.async_fn("setState", move |ctx, args, done| {
                let payload = data_to_json(&Data::from_val(ctx, args.get(0)));
                let body = serde_json::json!({ "state": payload }).to_string();
                let path = format!("/state/{app_id_set}");
                std::thread::spawn(move || {
                    let ok = daemon::http_post_json(&path, &body).is_some();
                    done.complete(ok);
                });
                Ok(())
            });

            let ask = ctx.async_fn("ask", move |ctx, args, done| {
                let prompt = match Data::from_val(ctx, args.get(0)) {
                    Data::String(s) => s,
                    other => data_to_json(&other).to_string(),
                };
                let extra = data_to_json(&Data::from_val(ctx, args.get(1)));
                let body = serde_json::json!({
                    "app": app_id_ask,
                    "prompt": prompt,
                    "context": extra,
                })
                .to_string();
                std::thread::spawn(move || {
                    let resp = daemon::http_post_json("/ask", &body)
                        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
                        .map(|v| json_to_data(&v))
                        .unwrap_or(Data::Nil);
                    done.complete(resp);
                });
                Ok(())
            });

            let approve = ctx.async_fn("approve", move |ctx, args, done| {
                let action = match Data::from_val(ctx, args.get(0)) {
                    Data::String(s) => s,
                    other => data_to_json(&other).to_string(),
                };
                let body = serde_json::json!({
                    "app": app_id_apr,
                    "action": action,
                })
                .to_string();
                std::thread::spawn(move || {
                    let resp = daemon::http_post_json("/approvals", &body)
                        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
                        .map(|v| json_to_data(&v))
                        .unwrap_or(Data::Nil);
                    done.complete(resp);
                });
                Ok(())
            });

            let open_url = ctx.new_local_fn("openUrl", |ctx, args| {
                if let Data::String(u) = Data::from_val(ctx, args.get(0)) {
                    open_url_detached(&u);
                }
                Ok(Val::UNDEFINED)
            });

            let obj = ctx.new_object(6);
            let id_val = ctx.new_str(&id_setup);
            ctx.obj_set_str(obj, "appId", id_val);
            ctx.obj_set_str(obj, "getState", get_state);
            ctx.obj_set_str(obj, "setState", set_state);
            ctx.obj_set_str(obj, "ask", ask);
            ctx.obj_set_str(obj, "approve", approve);
            ctx.obj_set_str(obj, "openUrl", open_url);
            host.register_module("@world/api", obj);
            Ok(())
        })
}

impl HostState {
    fn new() -> Self {
        let snap = daemon::fetch_snapshot();
        let mut s = Self {
            snap,
            active_app: None,
            script: None,
            script_dir: None,
            waker: None,
            launcher: None,
            status_note: None,
        };
        let mut args = std::env::args().skip(1);
        while let Some(a) = args.next() {
            if a == "--app" {
                if let Some(id) = args.next() {
                    s.open_app(&id);
                }
            }
        }
        s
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
                let opts = world_script_options(entry.id.clone());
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
                self.status_note = None;
                return;
            }
        }
        self.script = None;
        self.script_dir = Some(dir);
        self.active_app = Some(entry.id);
        self.status_note = Some(
            "HTML app (no init.js Rune script yet — Open in Browser or ask your agent to port to @rune/ui)"
                .to_string(),
        );
    }
}

struct PaletteState {
    query: TextEdit,
    picked: usize,
    apps: Vec<WorldAppEntry>,
    me: AppHandle<PaletteState>,
    host: AppHandle<HostState>,
}

struct ApprovalOverlayState {
    items: Vec<ApprovalItem>,
    host: AppHandle<HostState>,
}

fn contains_ci(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return true;
    }
    haystack.to_lowercase().contains(&needle.to_lowercase())
}

fn filtered_apps<'a>(apps: &'a [WorldAppEntry], query: &str) -> Vec<&'a WorldAppEntry> {
    apps.iter()
        .filter(|a| {
            contains_ci(&a.title, query)
                || contains_ci(&a.id, query)
                || contains_ci(&a.description, query)
        })
        .collect()
}

fn host_view(s: &HostState, cx: &mut Cx<HostState>) -> El {
    let dark = cx.system_dark();
    let t = tok::theme(dark);

    if let Some(script) = &s.script {
        return col()
            .key("world-canvas-app")
            .w_full()
            .h_full()
            .fill(t.bg)
            .child(script.view(cx));
    }

    let accent = if dark {
        Color { r: 0.28, g: 0.58, b: 1.0, a: 1.0 }
    } else {
        Color { r: 0.0, g: 0.45, b: 0.95, a: 1.0 }
    };
    let dot_color = if s.snap.online {
        Color { r: 0.18, g: 0.78, b: 0.44, a: 1.0 }
    } else {
        Color { r: 0.92, g: 0.34, b: 0.28, a: 1.0 }
    };

    let mut root = col()
        .key("world-bare-host")
        .w_full()
        .h_full()
        .fill(t.bg)
        .center()
        .gap(16.0)
        .px(space::S6);

    root = root.child(
        col()
            .center()
            .gap(space::S2)
            .child(
                row()
                    .gap(8.0)
                    .center()
                    .child(el().size(8.0, 8.0).radius(4.0).fill(dot_color))
                    .child(
                        text(if let Some(id) = &s.active_app {
                            id.clone()
                        } else {
                            "World".to_string()
                        })
                        .font(type_::TITLE)
                        .color(t.text),
                    ),
            )
            .child(
                text(if let Some(note) = &s.status_note {
                    note.clone()
                } else if s.snap.online {
                    format!(
                        "{} · v{} · {} {}",
                        s.snap.hostname,
                        s.snap.version,
                        s.snap.apps.len(),
                        if s.snap.apps.len() == 1 { "app" } else { "apps" }
                    )
                } else {
                    "Connecting to local World daemon…".to_string()
                })
                .font(type_::BODY)
                .color(t.text_secondary),
            ),
    );

    let mut actions = row().gap(space::S2).center();
    actions = actions.child(
        row()
            .key("open-palette-btn")
            .role("button")
            .label("Open Command Palette")
            .h(32.0)
            .px(14.0)
            .center()
            .radius(radius::MD)
            .fill(t.card)
            .border(1.0, t.card_border)
            .on_press(|s: &mut HostState, _tx: &mut Tx| {
                if let Some(l) = &s.launcher {
                    let apps = s.snap.apps.clone();
                    l.update(move |p, _| {
                        p.apps = apps;
                        p.query.clear();
                        p.picked = 0;
                    });
                    l.open();
                }
            })
            .child(text("⌘K  Open App").font(type_::LABEL).color(t.text)),
    );

    if let Some(app_id) = s.active_app.clone() {
        let url = format!("http://127.0.0.1:{}/apps/{}/", daemon::BRIDGE_PORT, app_id);
        actions = actions.child(
            row()
                .key("open-in-browser-btn")
                .role("button")
                .label("Open in Browser")
                .h(32.0)
                .px(14.0)
                .center()
                .radius(radius::MD)
                .fill(accent.alpha(0.14))
                .border(1.0, accent.alpha(0.35))
                .on_press(move |_s: &mut HostState, _tx: &mut Tx| {
                    open_url_detached(&url);
                })
                .child(text("Open in Browser").font(type_::LABEL).color(accent)),
        );
    }

    root = root.child(actions);

    if !s.snap.apps.is_empty() && s.active_app.is_none() {
        let mut list = row().gap(space::S2).center();
        for app in s.snap.apps.iter().take(6) {
            let id = app.id.clone();
            let title = app.title.clone();
            list = list.child(
                row()
                    .key(format!("chip-{}", app.id))
                    .role("button")
                    .label(&title)
                    .h(30.0)
                    .px(12.0)
                    .center()
                    .radius(radius::MD)
                    .fill(t.card)
                    .border(1.0, t.card_border)
                    .on_press(move |s: &mut HostState, _tx: &mut Tx| {
                        s.open_app(&id);
                    })
                    .child(text(title).font(type_::LABEL).color(t.text)),
            );
        }
        root = root.child(list);
    }

    root
}

fn palette_view(s: &PaletteState, cx: &mut Cx<PaletteState>) -> El {
    let dark = cx.system_dark();
    let t = tok::theme(dark);
    let accent = Color { r: 0.22, g: 0.54, b: 1.0, a: 1.0 };

    let matches = filtered_apps(&s.apps, &s.query.text);

    let mut card = col()
        .key("palette-card")
        .w_full()
        .h_full()
        .fill(t.bg)
        .radius(14.0)
        .border(1.0, t.card_border)
        .px(14.0)
        .py(12.0)
        .gap(10.0);

    card = card.child(
        row()
            .w_full()
            .h(36.0)
            .px(10.0)
            .radius(8.0)
            .fill(t.card)
            .border(1.0, t.card_border)
            .center()
            .child(
                text_input(&s.query, type_::BODY.lh(24.0))
                    .key("palette-input")
                    .label("Switch app")
                    .single_line()
                    .grow(1.0)
                    .color(t.text)
                    .placeholder("Switch app or search…", t.text_secondary)
                    .on_edit(|s: &mut PaletteState| &mut s.query)
                    .on_input_change(|s: &mut PaletteState, _| s.picked = 0)
                    .on_input_key(|s: &mut PaletteState, ev: &KeyEvent, tx: &mut Tx| {
                        let count = filtered_apps(&s.apps, &s.query.text).len();
                        match ev.key {
                            Key::Down if count > 0 => s.picked = (s.picked + 1) % count,
                            Key::Up if count > 0 => s.picked = (s.picked + count - 1) % count,
                            Key::Escape => tx.close_window(),
                            _ => return false,
                        }
                        true
                    })
                    .on_submit(|s: &mut PaletteState, tx: &mut Tx| {
                        let matches = filtered_apps(&s.apps, &s.query.text);
                        if let Some(app) = matches.get(s.picked) {
                            let id = app.id.clone();
                            s.host.update(move |h, _| h.open_app(&id));
                            s.host.focus();
                            s.query.clear();
                            tx.close_window();
                        }
                    }),
            ),
    );

    if matches.is_empty() {
        card = card.child(
            col()
                .w_full()
                .py(16.0)
                .center()
                .child(text("No apps found").font(type_::BODY).color(t.text_secondary)),
        );
    } else {
        let mut rows = col().w_full().gap(4.0);
        for (idx, app) in matches.iter().take(6).enumerate() {
            let selected = idx == s.picked;
            let app_id = app.id.clone();
            let title = app.title.clone();
            let desc = app.description.clone();
            rows = rows.child(
                row()
                    .key(format!("pal-row-{idx}"))
                    .role("button")
                    .label(&title)
                    .w_full()
                    .h(38.0)
                    .px(10.0)
                    .center_y()
                    .radius(8.0)
                    .fill(if selected { accent.alpha(0.16) } else { t.card })
                    .border(
                        1.0,
                        if selected { accent.alpha(0.45) } else { t.card_border },
                    )
                    .gap(8.0)
                    .on_press(move |s: &mut PaletteState, tx: &mut Tx| {
                        let id = app_id.clone();
                        s.host.update(move |h, _| h.open_app(&id));
                        s.host.focus();
                        s.query.clear();
                        tx.close_window();
                    })
                    .child(text(title).font(type_::LABEL).color(t.text))
                    .child(
                        text(if desc.is_empty() { app.id.clone() } else { desc })
                            .font(type_::LABEL)
                            .color(t.text_secondary),
                    ),
            );
        }
        card = card.child(rows);
    }

    card
}

fn approval_overlay_view(s: &ApprovalOverlayState, cx: &mut Cx<ApprovalOverlayState>) -> El {
    let dark = cx.system_dark();
    let t = tok::theme(dark);
    let approve_col = Color { r: 0.16, g: 0.76, b: 0.42, a: 1.0 };
    let deny_col = Color { r: 0.90, g: 0.30, b: 0.26, a: 1.0 };

    let Some(first) = s.items.first() else {
        return el().size(1.0, 1.0);
    };

    let id_approve = first.id.clone();
    let id_deny = first.id.clone();

    col()
        .key("approval-gate-card")
        .w_full()
        .h_full()
        .fill(t.bg)
        .radius(14.0)
        .border(1.0, t.card_border)
        .px(14.0)
        .py(12.0)
        .gap(8.0)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .child(text("Approval Required").font(type_::LABEL).color(t.text))
                .child(
                    text(format!("· {}", first.app))
                        .font(type_::LABEL)
                        .color(t.text_secondary),
                ),
        )
        .child(text(first.action.clone()).font(type_::BODY).color(t.text))
        .child(
            row()
                .w_full()
                .gap(8.0)
                .child(
                    row()
                        .key("apr-approve")
                        .role("button")
                        .label("Approve")
                        .h(30.0)
                        .px(12.0)
                        .center()
                        .radius(8.0)
                        .fill(approve_col.alpha(0.18))
                        .border(1.0, approve_col.alpha(0.5))
                        .on_press(move |s: &mut ApprovalOverlayState, _tx: &mut Tx| {
                            let id = id_approve.clone();
                            let id2 = id.clone();
                            s.items.retain(|a| a.id != id);
                            std::thread::spawn(move || {
                                let _ = daemon::decide_approval(&id, true);
                            });
                            s.host.update(move |h, _| {
                                h.snap.pending_approvals.retain(|a| a.id != id2);
                            });
                        })
                        .child(text("Approve").font(type_::LABEL).color(approve_col)),
                )
                .child(
                    row()
                        .key("apr-deny")
                        .role("button")
                        .label("Deny")
                        .h(30.0)
                        .px(12.0)
                        .center()
                        .radius(8.0)
                        .fill(deny_col.alpha(0.15))
                        .border(1.0, deny_col.alpha(0.45))
                        .on_press(move |s: &mut ApprovalOverlayState, _tx: &mut Tx| {
                            let id = id_deny.clone();
                            let id2 = id.clone();
                            s.items.retain(|a| a.id != id);
                            std::thread::spawn(move || {
                                let _ = daemon::decide_approval(&id, false);
                            });
                            s.host.update(move |h, _| {
                                h.snap.pending_approvals.retain(|a| a.id != id2);
                            });
                        })
                        .child(text("Deny").font(type_::LABEL).color(deny_col)),
                ),
        )
}

struct InspectRingState {
    visible: bool,
}

fn inspect_ring_view(s: &InspectRingState, _cx: &mut Cx<InspectRingState>) -> El {
    if !s.visible {
        return el().size(1.0, 1.0);
    }
    let accent = Color { r: 0.22, g: 0.54, b: 1.0, a: 1.0 };
    el()
        .key("inspect-ring")
        .w_full()
        .h_full()
        .radius(6.0)
        .fill(accent.alpha(0.08))
        .border(2.0, accent.alpha(0.92))
}

struct InspectHudState {
    target: inspector::InspectTarget,
    prompt: TextEdit,
    sending: bool,
    status: Option<String>,
    me: AppHandle<InspectHudState>,
    ring: OverlayHandle<InspectRingState>,
}

fn submit_inspect_ask(s: &mut InspectHudState, tx: &mut Tx) {
    let prompt_text = s.prompt.text.trim().to_string();
    if prompt_text.is_empty() || s.sending {
        return;
    }
    s.sending = true;
    s.status = Some("Sending to agent…".to_string());
    let target = s.target.clone();
    let me = s.me.clone();
    let ring = s.ring.clone();
    std::thread::spawn(move || {
        let body = serde_json::json!({
            "app": "os-inspector",
            "prompt": prompt_text,
            "context": target.to_context_json(),
        })
        .to_string();
        let ok = daemon::http_post_json("/ask", &body).is_some();
        me.update(move |st, tx| {
            st.sending = false;
            if ok {
                st.prompt.clear();
                st.status = None;
                ring.hide();
                tx.close_window();
            } else {
                st.status = Some("Daemon unreachable".to_string());
            }
        });
    });
    let _ = tx;
}

fn inspect_hud_view(s: &InspectHudState, cx: &mut Cx<InspectHudState>) -> El {
    let dark = cx.system_dark();
    let t = tok::theme(dark);
    let accent = Color { r: 0.22, g: 0.54, b: 1.0, a: 1.0 };

    let title = s.target.display_title();
    let subtitle = s.target.subtitle();

    let mut card = col()
        .key("inspect-hud-card")
        .w_full()
        .h_full()
        .fill(t.bg)
        .radius(14.0)
        .border(1.0, t.card_border)
        .px(14.0)
        .py(12.0)
        .gap(8.0);

    // Header row: badge + app/role + dismiss
    card = card.child(
        row()
            .w_full()
            .center_y()
            .gap(8.0)
            .child(
                row()
                    .h(20.0)
                    .px(7.0)
                    .center()
                    .radius(5.0)
                    .fill(accent.alpha(0.16))
                    .border(1.0, accent.alpha(0.4))
                    .child(text("⌥⇧Click").font(type_::LABEL).color(accent)),
            )
            .child(
                text(subtitle)
                    .font(type_::LABEL)
                    .color(t.text_secondary)
                    .grow(1.0),
            )
            .child(
                row()
                    .key("inspect-close")
                    .role("button")
                    .label("Close")
                    .h(22.0)
                    .px(7.0)
                    .center()
                    .radius(6.0)
                    .fill(t.card)
                    .on_press(|s: &mut InspectHudState, tx: &mut Tx| {
                        s.ring.hide();
                        tx.close_window();
                    })
                    .child(text("Esc").font(type_::LABEL).color(t.text_secondary)),
            ),
    );

    // Element title
    card = card.child(text(title).font(type_::BODY).color(t.text));

    // Prompt input
    card = card.child(
        row()
            .w_full()
            .h(36.0)
            .px(10.0)
            .radius(8.0)
            .fill(t.card)
            .border(1.0, t.card_border)
            .center_y()
            .child(
                text_input(&s.prompt, type_::BODY.lh(24.0))
                    .key("inspect-prompt-input")
                    .label("Ask your agent about this element")
                    .single_line()
                    .grow(1.0)
                    .color(t.text)
                    .placeholder("Ask your agent about this…", t.text_secondary)
                    .on_edit(|s: &mut InspectHudState| &mut s.prompt)
                    .on_input_key(|s: &mut InspectHudState, ev: &KeyEvent, tx: &mut Tx| {
                        if ev.key == Key::Escape {
                            s.ring.hide();
                            tx.close_window();
                            return true;
                        }
                        false
                    })
                    .on_submit(|s: &mut InspectHudState, tx: &mut Tx| {
                        submit_inspect_ask(s, tx);
                    }),
            ),
    );

    // Footer: status / crop indicator + Send button
    let crop_label = if let Some(st) = &s.status {
        st.clone()
    } else if s.target.crop_path.is_some() {
        "Crop captured · ↵ Send".to_string()
    } else {
        "↵ Send to agent".to_string()
    };

    card = card.child(
        row()
            .w_full()
            .center_y()
            .gap(8.0)
            .child(
                text(crop_label)
                    .font(type_::LABEL)
                    .color(t.text_secondary)
                    .grow(1.0),
            )
            .child(
                row()
                    .key("inspect-send")
                    .role("button")
                    .label("Send")
                    .h(28.0)
                    .px(12.0)
                    .center()
                    .radius(7.0)
                    .fill(accent.alpha(0.2))
                    .border(1.0, accent.alpha(0.5))
                    .on_press(|s: &mut InspectHudState, tx: &mut Tx| {
                        submit_inspect_ask(s, tx);
                    })
                    .child(
                        text(if s.sending { "Sending…" } else { "Send" })
                            .font(type_::LABEL)
                            .color(accent),
                    ),
            ),
    );

    card
}

fn clamp_hud_rect(
    target: &inspector::InspectTarget,
    displays: &[rune::Display],
) -> (f32, f32, f32, f32) {
    let hud_w = 380.0_f32;
    let hud_h = 166.0_f32;
    let pad = 14.0_f32;

    let (el_x, el_y, el_w, el_h) = target
        .frame
        .unwrap_or((target.click_x - 20.0, target.click_y - 20.0, 40.0, 40.0));

    // Find display containing the click (fallback to primary or 1440x900)
    let (dx, dy, dw, dh) = displays
        .iter()
        .find(|d| {
            let (px, py) = (d.position.0 as f32, d.position.1 as f32);
            let (sw, sh) = (d.size.0 as f32, d.size.1 as f32);
            target.click_x >= px
                && target.click_x <= px + sw
                && target.click_y >= py
                && target.click_y <= py + sh
        })
        .or_else(|| displays.first())
        .map(|d| (d.position.0 as f32, d.position.1 as f32, d.size.0 as f32, d.size.1 as f32))
        .unwrap_or((0.0, 0.0, 1440.0, 900.0));

    // Prefer placing beside the element (right, then left, then below, then above) so it never overlaps
    let x = if el_x + el_w + pad + hud_w <= dx + dw - pad {
        el_x + el_w + pad
    } else if el_x - pad - hud_w >= dx + pad {
        el_x - pad - hud_w
    } else {
        (el_x + (el_w - hud_w) * 0.5).clamp(dx + pad, (dx + dw - hud_w - pad).max(dx + pad))
    };

    let y = if el_x + el_w + pad + hud_w <= dx + dw - pad || el_x - pad - hud_w >= dx + pad {
        el_y.clamp(dy + pad + 28.0, (dy + dh - hud_h - pad).max(dy + pad))
    } else if el_y + el_h + pad + hud_h <= dy + dh - pad {
        el_y + el_h + pad
    } else {
        (el_y - pad - hud_h).max(dy + pad + 28.0)
    };

    (x, y, hud_w, hud_h)
}

fn open_url_detached(url: &str) {
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(url).spawn();
    #[cfg(target_os = "linux")]
    let _ = std::process::Command::new("xdg-open").arg(url).spawn();
}

fn tray_icon() -> TrayIcon {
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
            // Crisp solid planet core
            let orb = (8.6 - dist).clamp(0.0, 1.0);
            // Tilted orbital ring
            let rx = dx * ca - dy * sa;
            let ry = dx * sa + dy * ca;
            let ex = rx / ra;
            let ey = ry / rb;
            let ed = (ex * ex + ey * ey).sqrt();
            let grad = ((ex / ra).powi(2) + (ey / rb).powi(2)).sqrt() + 1e-6;
            let d_ring = (ed - 1.0).abs() / grad;
            let mut ring = (1.65 - d_ring).clamp(0.0, 1.0);
            // Subtle gap where front ring crosses the orb silhouette for crisp legibility at 18pt
            if ry >= 0.0 && dist < 10.6 && ring > 0.0 {
                // Keep front ring bright; carve tiny halo behind it
            }
            let orb_carved = if ry >= 0.0 && d_ring < 2.8 { 0.0 } else { orb };
            // Back ring hidden behind orb
            if ry < 0.0 && dist < 9.5 {
                ring = 0.0;
            }
            // Satellite dot
            let sd = ((x as f32 - sx).powi(2) + (y as f32 - sy).powi(2)).sqrt();
            let sat = (2.6 - sd).clamp(0.0, 1.0);

            let alpha = (orb_carved.max(ring).max(sat) * 255.0).round() as u8;
            let idx = ((y * SIZE + x) * 4) as usize;
            pixels[idx..idx + 4].copy_from_slice(&[245, 245, 245, alpha]);
        }
    }
    TrayIcon::rgba(SIZE, SIZE, pixels).template(true)
}

fn build_tray_menu(apps: &[WorldAppEntry], inspector_on: bool) -> Vec<TrayItem> {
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

    let supervisor = if !headless {
        Some(Arc::new(DaemonSupervisor::start_if_needed()))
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
                if let Some(script) = &s.script {
                    script.poll(now, tx)
                } else {
                    false
                }
            }),
            ..AppSpec::new("World", (980.0, 680.0), HostState::new, host_view)
        };

        let mut host_app = App::new(host_spec).keep_running();

        let host_handle = host_app.handle();

        let approval_overlay: OverlayHandle<ApprovalOverlayState> = host_app.overlay(
            OverlaySpec::new("world-approval-gate", (340.0, 128.0), approval_overlay_view)
                .edge(ScreenEdge::Top)
                .margin(18.0)
                .align(Align::End)
                .inset(18.0)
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

        let inspect_spec = AppSpec::new(
            "World Inspector",
            (380.0, 166.0),
            || unreachable!(),
            inspect_hud_view,
        );
        let inspect_app = App::new(inspect_spec).windowless();
        let inspect_handle = inspect_app.handle();
        let me_for_insp = inspect_handle.clone();
        let ring_for_insp = inspect_ring.clone();

        let inspect_app = inspect_app
            .init(move || {
                let mut prompt = TextEdit::new("");
                prompt.focused = true;
                InspectHudState {
                    target: inspector::InspectTarget {
                        app_name: "Chrome".to_string(),
                        role: "AXButton".to_string(),
                        title: "Inspect any element with ⌥⇧Click".to_string(),
                        ..Default::default()
                    },
                    prompt,
                    sending: false,
                    status: None,
                    me: me_for_insp.clone(),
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
            (520.0, 320.0),
            || unreachable!(),
            palette_view,
        );
        let palette_app = App::new(palette_spec).windowless();
        let palette_handle = palette_app.handle();
        let host_for_pal = host_handle.clone();
        let me_for_pal = palette_handle.clone();

        let palette_app = palette_app
            .init(move || {
                let mut query = TextEdit::new("");
                query.focused = true;
                PaletteState {
                    query,
                    picked: 0,
                    apps: daemon::fetch_snapshot().apps,
                    me: me_for_pal.clone(),
                    host: host_for_pal.clone(),
                }
            })
            .global_shortcut("cmd+shift+k", |s, tx| {
                s.me.place(
                    DisplayTarget::Primary,
                    OverlayPlacement::Edge {
                        edge: ScreenEdge::Top,
                        margin: 140.0,
                        align: Align::Center,
                        inset: 0.0,
                    },
                );
                if let Some(token) = tx.activation_token() {
                    s.me.activate(token);
                } else {
                    s.me.open();
                }
            })
            .on_focus(|_, focused, tx| {
                if !focused {
                    tx.close_window();
                }
            });

        let pal_for_host = palette_handle.clone();
        host_handle.update(move |h, _| {
            h.launcher = Some(pal_for_host);
        });

        if !headless {
            let insp_hud = inspect_handle.clone();
            let insp_ring = inspect_ring.clone();
            let insp_displays = displays_snapshot.clone();
            let global_inspector = Arc::new(inspector::GlobalInspector::start(move |target| {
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
                    st.status = None;
                });
                insp_hud.open();
            }));

            let poll_host = host_handle.clone();
            let poll_overlay = approval_overlay.clone();
            let poll_tray = tray_slot.clone();
            let poll_insp = global_inspector.clone();
            let overlay_shown = Arc::new(AtomicBool::new(false));
            std::thread::spawn(move || loop {
                let snap = daemon::fetch_snapshot();
                let has_approvals = !snap.pending_approvals.is_empty();
                let approvals = snap.pending_approvals.clone();
                let apps_for_tray = snap.apps.clone();

                poll_host.update(move |h, _| {
                    h.snap = snap;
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

                std::thread::sleep(Duration::from_secs(2));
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
                            std::thread::spawn(move || sup.restart());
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
        } else {
            WindowOptions::default()
                .visible(false)
                .borderless(true)
                .transparent(true)
                .resizable(false)
                .min_size((420.0, 180.0))
        };

        let inspect_options = if cfg!(target_os = "macos") {
            WindowOptions::launcher_panel()
        } else {
            WindowOptions::default()
                .visible(false)
                .borderless(true)
                .transparent(true)
                .resizable(false)
                .min_size((360.0, 150.0))
        };

        let windows: Vec<rune::AnyWindowSpec> = vec![
            WindowSpec::from_app("world", host_app).into(),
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
