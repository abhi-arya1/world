use std::rc::Rc;

use rune::Color;
use rune_psychoscript::{Data, LogLevel, ScriptOptions, Val};

use crate::daemon;
use crate::design::Palette;
use crate::settings::AppSettings;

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

/// Build a rune-psychoscript color palette synced to World's active AppearanceMode + ThemePreset.
pub(crate) fn make_script_palette(settings: AppSettings) -> rune_psychoscript::Palette {
    Rc::new(move |name: &str, system_dark: bool| {
        let p = Palette::for_settings(&settings, system_dark);
        let control_bg = if p.dark {
            Color::WHITE.alpha(0.08)
        } else {
            Color::BLACK.alpha(0.06)
        };
        let control_track = if p.dark {
            Color::WHITE.alpha(0.14)
        } else {
            Color::BLACK.alpha(0.11)
        };
        Some(match name {
            "bg" => p.canvas,
            "bg-deep" => p.bg_deep,
            "card" | "surface" => p.surface,
            "card-border" => p.hairline_strong,
            "text" | "ink" => p.ink,
            "text-secondary" | "ink-secondary" => p.ink_secondary,
            "text-tertiary" | "ink-tertiary" => p.ink_tertiary,
            "separator" => p.hairline,
            "hover" => p.hover,
            "press" => p.press,
            "control-off" => control_bg,
            "control-track" => control_track,
            "selected" => p.accent_wash,
            "indicator" | "accent" => p.accent,
            "accent-wash" => p.accent_wash,
            "primary-bg" => p.primary_bg,
            "primary-ink" => p.primary_ink,
            "live" => p.live,
            "pending" => p.pending,
            "danger" => p.danger,
            _ => return None,
        })
    })
}

pub(crate) fn world_script_options(app_id: String, settings: AppSettings) -> ScriptOptions {
    let id_log = app_id.clone();
    let id_setup = app_id;
    ScriptOptions::new()
        .palette(make_script_palette(settings))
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
                let body = payload.to_string();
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

            let decide_approval = ctx.async_fn("decideApproval", move |ctx, args, done| {
                let id = match Data::from_val(ctx, args.get(0)) {
                    Data::String(s) => s,
                    _ => String::new(),
                };
                let ok = matches!(Data::from_val(ctx, args.get(1)), Data::Bool(true));
                let note = match Data::from_val(ctx, args.get(2)) {
                    Data::String(s) => s,
                    _ => "space".to_string(),
                };
                let verb = if ok { "approve" } else { "deny" };
                let path = format!("/approvals/{id}/{verb}");
                let body = serde_json::json!({ "note": note }).to_string();
                std::thread::spawn(move || {
                    let resp = daemon::http_post_json(&path, &body).is_some();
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

            let obj = ctx.new_object(7);
            let id_val = ctx.new_str(&id_setup);
            ctx.obj_set_str(obj, "appId", id_val);
            ctx.obj_set_str(obj, "getState", get_state);
            ctx.obj_set_str(obj, "setState", set_state);
            ctx.obj_set_str(obj, "ask", ask);
            ctx.obj_set_str(obj, "approve", approve);
            ctx.obj_set_str(obj, "decideApproval", decide_approval);
            ctx.obj_set_str(obj, "openUrl", open_url);
            host.register_module("@world/api", obj);
            Ok(())
        })
}


pub(crate) fn open_url_detached(url: &str) {
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(url).spawn();
    #[cfg(target_os = "linux")]
    let _ = std::process::Command::new("xdg-open").arg(url).spawn();
}

