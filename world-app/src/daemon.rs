use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::Deserialize;

pub const BRIDGE_PORT: u16 = 47832;

#[derive(Clone, Debug, Default, Deserialize)]
pub struct WorldAppEntry {
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub dir: String,
}

#[allow(dead_code)]
#[derive(Clone, Debug, Default, Deserialize)]
pub struct ApprovalItem {
    pub id: String,
    #[serde(default)]
    pub app: String,
    #[serde(default)]
    pub action: String,
    #[serde(default)]
    pub detail: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub created_ms: u64,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct DaemonSnapshot {
    pub online: bool,
    pub version: String,
    pub hostname: String,
    pub tailscale_dns: Option<String>,
    pub tailscale_ip: Option<String>,
    pub tailscale_mode: Option<String>,
    pub tailscale_url: Option<String>,
    pub tailscale_auth_url: Option<String>,
    pub apps: Vec<WorldAppEntry>,
    pub pending_approvals: Vec<ApprovalItem>,
}

pub struct DaemonSupervisor {
    child: Arc<Mutex<Option<Child>>>,
}

impl DaemonSupervisor {
    pub fn start_if_needed(tailscale: bool) -> Self {
        let sup = Self {
            child: Arc::new(Mutex::new(None)),
        };
        if http_get("/me").is_none() {
            sup.spawn_child(tailscale);
        }
        sup
    }

    pub fn start(&self, tailscale: bool) {
        if http_get("/me").is_some() {
            return;
        }
        self.spawn_child(tailscale);
    }

    pub fn restart(&self, tailscale: bool) {
        self.stop();
        // Wait up to 2s for the old bridge socket to release before spawning
        for _ in 0..20 {
            if http_get("/me").is_none() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        self.spawn_child(tailscale);
    }

    pub fn stop(&self) {
        if let Ok(mut guard) = self.child.lock() {
            if let Some(mut c) = guard.take() {
                let _ = c.kill();
                let _ = c.wait();
            }
        }
        // Also stop any detached daemon listening on the local bridge
        let _ = Command::new("pkill").args(["-f", "world server run"]).status();
        std::thread::sleep(Duration::from_millis(150));
    }

    fn spawn_child(&self, tailscale: bool) {
        let Some(bin) = find_world_binary() else {
            eprintln!("world-app: could not locate 'world' binary");
            return;
        };
        let mut args = vec!["server", "run", "--no-prompt"];
        if tailscale {
            args.push("--tailscale");
        }
        match Command::new(&bin)
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(child) => {
                if let Ok(mut guard) = self.child.lock() {
                    *guard = Some(child);
                }
            }
            Err(e) => eprintln!("world-app: failed to spawn {}: {e}", bin.display()),
        }
    }
}

impl Drop for DaemonSupervisor {
    fn drop(&mut self) {
        self.stop();
    }
}

pub fn find_world_binary() -> Option<PathBuf> {
    let candidates = ["/opt/homebrew/bin/world", "/usr/local/bin/world"];
    for c in candidates {
        let p = PathBuf::from(c);
        if p.is_file() {
            return Some(p);
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        let local = PathBuf::from(home).join(".local/bin/world");
        if local.is_file() {
            return Some(local);
        }
    }
    Some(PathBuf::from("world"))
}

pub fn apps_root_dir() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
    PathBuf::from(home).join(".local/state/world/apps")
}

pub fn fetch_snapshot() -> DaemonSnapshot {
    let mut snap = DaemonSnapshot::default();
    if let Some(me_body) = http_get("/me") {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&me_body) {
            snap.online = v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false);
            snap.version = v
                .get("version")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string();
            snap.hostname = v
                .get("hostname")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string();
            snap.tailscale_dns = v.get("tailscale_dns").and_then(|x| x.as_str()).map(|s| s.to_string());
            snap.tailscale_ip = v.get("tailscale_ip").and_then(|x| x.as_str()).map(|s| s.to_string());
            snap.tailscale_mode = v.get("tailscale_mode").and_then(|x| x.as_str()).map(|s| s.to_string());
            snap.tailscale_url = v.get("tailscale_url").and_then(|x| x.as_str()).map(|s| s.to_string());
            snap.tailscale_auth_url = v.get("tailscale_auth_url").and_then(|x| x.as_str()).map(|s| s.to_string());
        }
    }
    if snap.online {
        if let Some(apps_body) = http_get("/apps") {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&apps_body) {
                if let Some(arr) = v.get("apps").and_then(|x| x.as_array()) {
                    for item in arr {
                        let id = item
                            .get("id")
                            .and_then(|x| x.as_str())
                            .unwrap_or("")
                            .to_string();
                        if id.is_empty() {
                            continue;
                        }
                        let manifest = item.get("manifest").unwrap_or(item);
                        let title = manifest
                            .get("title")
                            .or_else(|| manifest.get("name"))
                            .and_then(|x| x.as_str())
                            .unwrap_or(&id)
                            .to_string();
                        let description = manifest
                            .get("description")
                            .and_then(|x| x.as_str())
                            .unwrap_or("")
                            .to_string();
                        let dir = item
                            .get("dir")
                            .and_then(|x| x.as_str())
                            .map(|s| s.to_string())
                            .unwrap_or_else(|| apps_root_dir().join(&id).display().to_string());
                        snap.apps.push(WorldAppEntry {
                            id,
                            title,
                            description,
                            dir,
                        });
                    }
                }
            }
        }
        // Also discover local native Rune apps (init.js) in apps_root_dir()
        if let Ok(entries) = std::fs::read_dir(apps_root_dir()) {
            for entry in entries.flatten() {
                let path = entry.path();
                if !path.is_dir() {
                    continue;
                }
                if !path.join("init.js").is_file() && !path.join("index.html").is_file() {
                    continue;
                }
                let Some(id) = path.file_name().and_then(|s| s.to_str()).map(|s| s.to_string()) else {
                    continue;
                };
                if snap.apps.iter().any(|a| a.id == id) {
                    continue;
                }
                let mut title = id
                    .split(['-', '_'])
                    .filter(|s| !s.is_empty())
                    .map(|part| {
                        let mut c = part.chars();
                        match c.next() {
                            Some(f) => format!("{}{}", f.to_uppercase(), c.as_str()),
                            None => String::new(),
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(" ");
                let mut description = String::new();
                if let Ok(raw) = std::fs::read_to_string(path.join("manifest.json")) {
                    if let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) {
                        if let Some(t) = v.get("title").and_then(|x| x.as_str()) {
                            if !t.trim().is_empty() {
                                title = t.to_string();
                            }
                        }
                        if let Some(d) = v.get("description").and_then(|x| x.as_str()) {
                            description = d.to_string();
                        }
                    }
                }
                snap.apps.push(WorldAppEntry {
                    id,
                    title,
                    description,
                    dir: path.display().to_string(),
                });
            }
        }
        if let Some(apr_body) = http_get("/approvals?pending=1") {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&apr_body) {
                if let Some(arr) = v.get("approvals").and_then(|x| x.as_array()) {
                    for item in arr {
                        if let Ok(apr) = serde_json::from_value::<ApprovalItem>(item.clone()) {
                            if apr.status == "pending" {
                                snap.pending_approvals.push(apr);
                            }
                        }
                    }
                }
            }
        }
    }
    snap
}

pub fn decide_approval(id: &str, approve: bool) -> bool {
    let verb = if approve { "approve" } else { "deny" };
    let path = format!("/approvals/{id}/{verb}");
    http_post_json(&path, "{}").is_some()
}

pub fn http_get(path: &str) -> Option<String> {
    http_request("GET", path, None)
}

pub fn http_post_json(path: &str, body: &str) -> Option<String> {
    http_request("POST", path, Some(body))
}

fn http_request(method: &str, path: &str, body: Option<&str>) -> Option<String> {
    let addr: SocketAddr = format!("127.0.0.1:{BRIDGE_PORT}").parse().ok()?;
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_millis(800)).ok()?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));

    let payload = body.unwrap_or("");
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{BRIDGE_PORT}\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{payload}",
        payload.len()
    );
    stream.write_all(req.as_bytes()).ok()?;
    let mut raw = Vec::new();
    let _ = stream.read_to_end(&mut raw);
    let text = String::from_utf8_lossy(&raw);
    let (_, body_part) = text.split_once("\r\n\r\n")?;
    Some(body_part.to_string())
}
