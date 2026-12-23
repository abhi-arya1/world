//! Contract tests for `docs/openapi.json`:
//! 1. Valid OpenAPI 3.1.0 structure and 100% `$ref` resolution.
//! 2. Zero route drift between `src/server/*.rs` and `docs/openapi.json` (both directions).
//! 3. Client compatibility invariants for `world-app`, `world-ios`, and `browser-extension`.

use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn load_openapi() -> Value {
    let path = repo_root().join("docs/openapi.json");
    let raw = fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()));
    serde_json::from_str(&raw)
        .unwrap_or_else(|e| panic!("docs/openapi.json is invalid JSON: {e}"))
}

fn canonicalize_path(path: &str) -> String {
    path.split('/')
        .map(|seg| {
            if seg.starts_with('{') && seg.ends_with('}') && seg.len() > 2 {
                "{param}"
            } else {
                seg
            }
        })
        .collect::<Vec<_>>()
        .join("/")
}

/// Extract all HTTP routes `(METHOD, canonical_path)` declared in `docs/openapi.json`.
fn extract_spec_routes(spec: &Value) -> BTreeMap<(String, String), String> {
    let mut out = BTreeMap::new();
    let paths = spec
        .get("paths")
        .and_then(Value::as_object)
        .expect("openapi.json missing top-level `paths` object");
    for (raw_path, item) in paths {
        let obj = item
            .as_object()
            .unwrap_or_else(|| panic!("path entry `{raw_path}` is not an object"));
        for method in ["get", "head", "post", "put", "patch", "delete", "options"] {
            if obj.contains_key(method) {
                let key = (method.to_ascii_uppercase(), canonicalize_path(raw_path));
                out.insert(key, raw_path.clone());
            }
        }
    }
    out
}

/// Strip `#[cfg(test)]` tail and single-line `//` comments so route scanning only inspects live server code.
fn strip_tests_and_comments(src: &str) -> String {
    let before_tests = src.split("#[cfg(test)]").next().unwrap_or(src);
    let mut out = String::with_capacity(before_tests.len());
    for line in before_tests.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("//") {
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}

/// Extract all `"..."` string literals from a Rust snippet.
fn extract_quoted_literals(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'"' {
            i += 1;
            let start = i;
            while i < bytes.len() && bytes[i] != b'"' {
                if bytes[i] == b'\\' {
                    i += 2;
                    continue;
                }
                i += 1;
            }
            if i <= bytes.len() {
                out.push(s[start..i].to_string());
            }
        }
        i += 1;
    }
    out
}

/// Extract HTTP method names (`GET`, `POST`, ...) mentioned in a Rust expression/pattern snippet.
fn extract_methods(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    for (needle, name) in [
        ("Method::GET", "GET"),
        ("Method::HEAD", "HEAD"),
        ("Method::POST", "POST"),
        ("Method::PUT", "PUT"),
        ("Method::PATCH", "PATCH"),
        ("Method::DELETE", "DELETE"),
    ] {
        if s.contains(needle) {
            out.push(name.to_string());
        }
    }
    out
}

/// Extract exact `(Method::X, "/path")` match arms and `method == Method::X && path == "/path"` guards
/// across a server source file.
fn scan_exact_routes(clean_src: &str, out: &mut BTreeSet<(String, String)>) {
    let norm: String = clean_src.split_whitespace().collect::<Vec<_>>().join(" ");

    // 1. Match arms: `(Method::X, "/a" | "/b") =>`
    let mut cursor = 0;
    while let Some(rel) = norm[cursor..].find("(Method::") {
        let start = cursor + rel;
        let mut depth = 0usize;
        let mut end = None;
        for (idx, ch) in norm[start..].char_indices() {
            match ch {
                '(' => depth += 1,
                ')' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        end = Some(start + idx + 1);
                        break;
                    }
                }
                _ => {}
            }
        }
        let Some(end_pos) = end else { break };
        let tuple = &norm[start..end_pos];
        let methods = extract_methods(tuple);
        for lit in extract_quoted_literals(tuple) {
            if (lit.starts_with('/') && !lit.ends_with('/')) || lit == "/" {
                for m in &methods {
                    out.insert((m.clone(), canonicalize_path(&lit)));
                }
            }
        }
        cursor = end_pos;
    }

    // 2. `if` guards combining `Method::` and `path == "/..."`.
    let mut pos = 0;
    while let Some(rel) = norm[pos..].find("if ") {
        let start = pos + rel;
        let Some(brace_rel) = norm[start..].find('{') else {
            break;
        };
        let cond = &norm[start..start + brace_rel];
        if cond.contains("Method::") && cond.contains("path ==") {
            let methods = extract_methods(cond);
            let mut ppos = 0;
            while let Some(prel) = cond[ppos..].find("path == ") {
                let after = &cond[ppos + prel + "path == ".len()..];
                if let Some(lit) = extract_quoted_literals(after).into_iter().next() {
                    if lit.starts_with('/') {
                        for m in &methods {
                            out.insert((m.clone(), canonicalize_path(&lit)));
                        }
                    }
                }
                ppos += prel + "path == ".len();
            }
        }
        pos = start + 3;
    }
}

/// Extract dynamic/prefix routes from `src/server/*.rs` by inspecting each file's prefix dispatchers.
fn scan_dynamic_routes(file_name: &str, clean_src: &str, out: &mut BTreeSet<(String, String)>) {
    let norm: String = clean_src.split_whitespace().collect::<Vec<_>>().join(" ");

    match file_name {
        "mod.rs" => {
            if norm.contains(r#"path == "/mcp""#) {
                for m in ["GET", "HEAD", "POST", "DELETE"] {
                    out.insert((m.to_string(), "/mcp".to_string()));
                }
            }
        }
        "displays_routes.rs" => {
            assert!(
                norm.contains(r#"path.strip_prefix("/displays/")"#),
                "displays_routes.rs prefix dispatcher changed; update openapi_contract.rs"
            );
            scan_sub_routes(&norm, "/displays/{param}", out);
        }
        "activities_routes.rs" => {
            assert!(
                norm.contains(r#"path.strip_prefix("/activities/")"#),
                "activities_routes.rs prefix dispatcher changed; update openapi_contract.rs"
            );
            scan_sub_routes(&norm, "/activities/{param}", out);
        }
        "comms.rs" => {
            if norm.contains(r#"path.strip_prefix("/webhooks/")"#) {
                out.insert(("DELETE".to_string(), "/webhooks/{param}".to_string()));
            }
            if norm.contains(r#"path.strip_prefix("/push/devices/")"#) {
                out.insert(("DELETE".to_string(), "/push/devices/{param}".to_string()));
            }
            if norm.contains(r#"path.strip_prefix("/widgets/")"#) {
                scan_sub_routes(&norm, "/widgets/{param}", out);
            }
        }
        "web_routes.rs" => {
            if let Some(mpos) = norm.find("match path {") {
                let tail = &norm[mpos..];
                for lit in extract_quoted_literals(tail) {
                    if lit.starts_with("/web/") {
                        out.insert(("POST".to_string(), lit));
                    }
                }
            }
            if norm.contains(r#"path.starts_with("/browser/jobs/")"#)
                && norm.contains(r#"path.ends_with("/reply")"#)
            {
                out.insert(("POST".to_string(), "/browser/jobs/{param}/reply".to_string()));
            }
        }
        "apps_routes.rs" => {
            if norm.contains(r#"p.starts_with("/captures/")"#) {
                out.insert(("GET".to_string(), "/captures/{param}".to_string()));
            }
            if let Some(spos) = norm.find(r#"path.strip_prefix("/state/")"#) {
                let block = &norm[spos..];
                let end = block.find(r#"path.strip_prefix("/asks/")"#).unwrap_or(block.len());
                for m in extract_methods(&block[..end]) {
                    out.insert((m, "/state/{param}".to_string()));
                }
            }
            if norm.contains(r#"path.strip_prefix("/asks/")"#)
                && norm.contains(r#"rest.strip_suffix("/reply")"#)
            {
                out.insert(("POST".to_string(), "/asks/{param}/reply".to_string()));
            }
            if let Some(apos) = norm.find(r#"path.strip_prefix("/activities/")"#) {
                let block = &norm[apos..];
                let end = block.find(r#"path.strip_prefix("/approvals/")"#).unwrap_or(block.len());
                for m in extract_methods(&block[..end]) {
                    out.insert((m, "/activities/{param}".to_string()));
                }
            }
            if norm.contains(r#"path.strip_prefix("/approvals/")"#) {
                if norm.contains(r#"sub == "approve""#) {
                    out.insert(("POST".to_string(), "/approvals/{param}/approve".to_string()));
                }
                if norm.contains(r#"sub == "deny""#) {
                    out.insert(("POST".to_string(), "/approvals/{param}/deny".to_string()));
                }
            }
            if let Some(apos) = norm.find(r#"path.strip_prefix("/apps/")"#) {
                let block = &norm[apos..];
                scan_sub_routes(block, "/apps/{param}", out);
                if block.contains("resolve_app_asset") {
                    out.insert(("GET".to_string(), "/apps/{param}/{param}".to_string()));
                    out.insert(("HEAD".to_string(), "/apps/{param}/{param}".to_string()));
                }
            }
        }
        _ => {}
    }
}

/// Scan `if <methods> && sub.is_empty()` and `if <methods> && sub == "<seg>"` inside a prefix handler.
fn scan_sub_routes(norm: &str, base: &str, out: &mut BTreeSet<(String, String)>) {
    let mut pos = 0;
    while let Some(rel) = norm[pos..].find("if ") {
        let start = pos + rel;
        let Some(brace_rel) = norm[start..].find('{') else {
            break;
        };
        let cond = &norm[start..start + brace_rel];
        if cond.contains("Method::") && (cond.contains("sub.is_empty()") || cond.contains("sub =="))
        {
            let methods = extract_methods(cond);
            if cond.contains("sub.is_empty()") {
                for m in &methods {
                    out.insert((m.clone(), base.to_string()));
                }
            }
            let mut spos = 0;
            while let Some(srel) = cond[spos..].find("sub == ") {
                let after = &cond[spos + srel + "sub == ".len()..];
                if let Some(seg) = extract_quoted_literals(after).into_iter().next() {
                    if !seg.is_empty() {
                        let full = format!("{base}/{seg}");
                        for m in &methods {
                            out.insert((m.clone(), full.clone()));
                        }
                    }
                }
                spos += srel + "sub == ".len();
            }
        }
        pos = start + 3;
    }
}

/// Collect every HTTP route `(METHOD, canonical_path)` dispatched across `src/server/*.rs`.
fn extract_server_routes(server_dir: &Path) -> BTreeSet<(String, String)> {
    let mut routes = BTreeSet::new();
    let route_files = [
        "mod.rs",
        "bridge.rs",
        "desktop_routes.rs",
        "apps_routes.rs",
        "fs_routes.rs",
        "web_routes.rs",
        "displays_routes.rs",
        "activities_routes.rs",
        "comms.rs",
    ];
    for file_name in route_files {
        let path = server_dir.join(file_name);
        let raw = fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()));
        let clean = strip_tests_and_comments(&raw);
        scan_exact_routes(&clean, &mut routes);
        scan_dynamic_routes(file_name, &clean, &mut routes);
    }
    routes
}

fn collect_refs(val: &Value, out: &mut Vec<String>) {
    match val {
        Value::Object(map) => {
            if let Some(Value::String(r)) = map.get("$ref") {
                out.push(r.clone());
            }
            for v in map.values() {
                collect_refs(v, out);
            }
        }
        Value::Array(arr) => {
            for v in arr {
                collect_refs(v, out);
            }
        }
        _ => {}
    }
}

fn resolve_json_pointer<'a>(doc: &'a Value, pointer: &str) -> Option<&'a Value> {
    let rest = pointer.strip_prefix("#/")?;
    let mut cur = doc;
    for part in rest.split('/') {
        let decoded = part.replace("~1", "/").replace("~0", "~");
        cur = cur.get(&decoded)?;
    }
    Some(cur)
}

#[test]
fn openapi_structure_and_refs_are_valid() {
    let spec = load_openapi();

    assert_eq!(
        spec.get("openapi").and_then(Value::as_str),
        Some("3.1.0"),
        "docs/openapi.json must declare OpenAPI 3.1.0"
    );

    let info = spec
        .get("info")
        .and_then(Value::as_object)
        .expect("missing `info` object");
    assert!(
        info.get("title").and_then(Value::as_str).is_some_and(|s| !s.is_empty()),
        "info.title must be non-empty"
    );
    assert_eq!(
        info.get("version").and_then(Value::as_str),
        Some(env!("CARGO_PKG_VERSION")),
        "docs/openapi.json info.version must stay in lockstep with Cargo.toml"
    );

    let schemas = spec
        .pointer("/components/schemas")
        .and_then(Value::as_object)
        .expect("missing components.schemas");
    assert!(
        schemas.len() >= 25,
        "expected rich component schemas, found only {}",
        schemas.len()
    );

    let security_schemes = spec
        .pointer("/components/securitySchemes")
        .and_then(Value::as_object)
        .expect("missing components.securitySchemes");
    assert!(security_schemes.contains_key("bridgeToken"));
    assert!(security_schemes.contains_key("tailscaleIdentity"));

    // Every $ref anywhere in the spec must resolve to a defined target.
    let mut refs = Vec::new();
    collect_refs(&spec, &mut refs);
    assert!(!refs.is_empty(), "expected $ref pointers in openapi.json");
    for r in refs {
        assert!(
            resolve_json_pointer(&spec, &r).is_some(),
            "unresolved $ref in docs/openapi.json: {r}"
        );
    }

    // Every operation must have a unique operationId, at least one tag, and at least one response.
    let mut op_ids = BTreeSet::new();
    let paths = spec.get("paths").and_then(Value::as_object).unwrap();
    for (p, item) in paths {
        for (method, op) in item.as_object().unwrap() {
            let op_id = op
                .get("operationId")
                .and_then(Value::as_str)
                .unwrap_or_else(|| panic!("{method} {p} missing operationId"));
            assert!(
                op_ids.insert(op_id.to_string()),
                "duplicate operationId `{op_id}` on {method} {p}"
            );
            assert!(
                op.get("tags")
                    .and_then(Value::as_array)
                    .is_some_and(|t| !t.is_empty()),
                "{method} {p} missing tags"
            );
            assert!(
                op.get("responses")
                    .and_then(Value::as_object)
                    .is_some_and(|r| !r.is_empty()),
                "{method} {p} missing responses"
            );
        }
    }
}

#[test]
fn openapi_zero_route_drift_with_server() {
    let spec = load_openapi();
    let spec_routes = extract_spec_routes(&spec);
    let server_routes = extract_server_routes(&repo_root().join("src/server"));

    let missing_in_spec: Vec<_> = server_routes
        .iter()
        .filter(|r| !spec_routes.contains_key(*r))
        .collect();
    let stale_in_spec: Vec<_> = spec_routes
        .iter()
        .filter(|(k, _)| !server_routes.contains(*k))
        .map(|((m, _), raw)| format!("{m} {raw}"))
        .collect();

    assert!(
        missing_in_spec.is_empty() && stale_in_spec.is_empty(),
        "OpenAPI route drift detected!\n  Missing from docs/openapi.json ({}): {missing_in_spec:?}\n  Stale/phantom in docs/openapi.json ({}): {stale_in_spec:?}",
        missing_in_spec.len(),
        stale_in_spec.len(),
    );
}

#[test]
fn openapi_client_schema_compatibility_contracts() {
    let spec = load_openapi();
    let schemas = spec
        .pointer("/components/schemas")
        .and_then(Value::as_object)
        .expect("missing components.schemas");

    let assert_props = |schema_name: &str, required_props: &[&str]| {
        let props = schemas
            .get(schema_name)
            .and_then(|s| s.get("properties"))
            .and_then(Value::as_object)
            .unwrap_or_else(|| panic!("schema `{schema_name}` missing or has no properties"));
        for prop in required_props {
            assert!(
                props.contains_key(*prop),
                "client compatibility break: schema `{schema_name}` is missing property `{prop}`"
            );
        }
    };

    // world-app/src/daemon.rs (`GET /snapshot`, `GET /me`, `GET /displays`, `GET /approvals`)
    assert_props(
        "SnapshotResponse",
        &[
            "ok",
            "pid",
            "version",
            "hostname",
            "tailscale_dns",
            "tailscale_ip",
            "tailscale_mode",
            "tailscale_url",
            "tailscale_auth_url",
            "apps",
            "displays",
            "pending_approvals",
        ],
    );
    assert_props(
        "MeResponse",
        &[
            "ok",
            "caller",
            "hostname",
            "version",
            "tailscale_dns",
            "tailscale_ip",
            "tailscale_mode",
            "tailscale_url",
            "tailscale_auth_url",
        ],
    );

    // world-ios/Shared/Models.swift (`GET /status`, `GET /displays`, `GET /apps`, `GET /widgets`, `GET /notifications`)
    assert_props(
        "StatusResponse",
        &["ok", "version", "platform", "hostname", "tailscale_url", "screen", "exec_enabled"],
    );
    assert_props(
        "DisplayInfo",
        &["id", "name", "width", "height", "control", "backend", "display_ref", "policy"],
    );
    assert_props("AppManifest", &["id", "title", "description", "icon"]);
    assert_props(
        "WidgetSpec",
        &[
            "id",
            "title",
            "subtitle",
            "icon",
            "accent",
            "sizes",
            "items",
            "actions",
            "open_target",
            "refresh_secs",
            "updated_at_ms",
        ],
    );
    assert_props("WidgetSnapshot", &["ok", "widgets"]);
    assert_props(
        "NotificationRecord",
        &["id", "title", "body", "source", "widget_id", "target", "silent", "created_at_ms"],
    );

    // Live Activities & Trajectory Recording contracts
    assert_props(
        "ActivityState",
        &["id", "title", "status", "needs_human", "state", "progress", "display_id", "approval_id"],
    );
    assert_props(
        "RecordingInfo",
        &["id", "display_id", "status", "started_at_ms", "fps", "frames_captured", "out_dir", "trace_path", "mp4_path"],
    );

    // Approvals & Asks
    assert_props("ApprovalItem", &["id", "app", "action", "detail", "status", "created_at_ms"]);
    assert_props("AskRequest", &["app", "prompt", "context"]);

    // browser-extension/background.js (`/browser/jobs/next`, `/captures`, `/bridge/mods/browser`)
    assert_props("BrowserFetchJob", &["id", "url", "method", "headers", "body", "host_match"]);
    assert_props("BrowserModBundle", &["id", "name", "urls", "css", "js", "updated_ms"]);
    assert_props("ApiCapture", &["id", "host", "title", "page_url", "captured_at_ms", "endpoints"]);

    // Security invariant: PushDevice HTTP response MUST expose has_push_secret and MUST NEVER expose push_secret.
    let push_props = schemas
        .get("PushDevice")
        .and_then(|s| s.get("properties"))
        .and_then(Value::as_object)
        .expect("missing PushDevice schema");
    assert!(
        push_props.contains_key("has_push_secret"),
        "PushDevice schema must document `has_push_secret`"
    );
    assert!(
        !push_props.contains_key("push_secret"),
        "security invariant violated: PushDevice response schema must NOT expose `push_secret`"
    );
}
