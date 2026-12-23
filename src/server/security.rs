//! Security guards for World's local HTTP bridge, Tailscale Serve CORS, and approvals.

use hyper::{Method, Response, StatusCode};

use super::{full_body, RespBody};

const DEFAULT_ALLOWED_EXTENSION_ID: &str = "fgomdnpmgomklndmdakfclkhklpnagka";

/// Constant-time byte slice equality to avoid timing side-channels on bearer tokens.
pub(super) fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff: u8 = 0;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Validates the HTTP Host header on TCP 127.0.0.1:47832 to defeat DNS rebinding.
pub(super) fn is_valid_loopback_host(host: &str) -> bool {
    let h = host.trim();
    if h.is_empty() {
        return false;
    }
    if let Some(rest) = h.strip_prefix('[') {
        let Some((addr, after)) = rest.split_once(']') else {
            return false;
        };
        if addr != "::1" {
            return false;
        }
        return after.is_empty()
            || after
                .strip_prefix(':')
                .is_some_and(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()));
    }
    let (name, port) = match h.split_once(':') {
        Some((n, p)) => (n, Some(p)),
        None => (h, None),
    };
    if let Some(p) = port {
        if p.is_empty() || !p.chars().all(|c| c.is_ascii_digit()) {
            return false;
        }
    }
    name.eq_ignore_ascii_case("localhost") || name == "127.0.0.1"
}

/// Origins permitted to receive CORS headers on the local bridge.
pub(super) fn is_allowed_bridge_origin(origin: &str) -> bool {
    let o = origin.trim();
    if o.starts_with("chrome-extension://") || o.starts_with("moz-extension://") {
        let rest = o.split_once("://").map(|(_, r)| r).unwrap_or("");
        return !rest.is_empty() && !rest.contains('/');
    }
    if let Some(rest) = o.strip_prefix("http://") {
        if rest.contains('/') {
            return false;
        }
        return is_valid_loopback_host(rest);
    }
    false
}

/// Origins permitted for extension CORS on Tailscale Serve (allowlisted extension IDs only).
pub(super) fn is_allowed_tailscale_extension_origin(origin: &str) -> bool {
    let o = origin.trim();
    let Some(id) = o
        .strip_prefix("chrome-extension://")
        .or_else(|| o.strip_prefix("moz-extension://"))
    else {
        return false;
    };
    if id.is_empty() || id.contains('/') {
        return false;
    }
    let allowed_raw = std::env::var("WORLD_ALLOWED_EXTENSION_IDS").unwrap_or_default();
    for entry in allowed_raw.split(',') {
        let e = entry.trim();
        if !e.is_empty() && e.eq_ignore_ascii_case(id) {
            return true;
        }
    }
    id.eq_ignore_ascii_case(DEFAULT_ALLOWED_EXTENSION_ID)
}

pub(super) fn is_approval_decision_path(path: &str) -> bool {
    if let Some(rest) = path.strip_prefix("/approvals/") {
        let mut parts = rest.splitn(2, '/');
        let id = parts.next().unwrap_or("");
        let sub = parts.next().unwrap_or("");
        return !id.is_empty() && (sub == "approve" || sub == "deny");
    }
    false
}

pub(super) fn is_bridge_query_token_route(method: &Method, path: &str) -> bool {
    (*method == Method::GET || *method == Method::HEAD)
        && (path == "/"
            || path == "/ui"
            || path == "/app"
            || path == "/events/stream"
            || path.starts_with("/sdk/"))
}

pub(super) fn attach_bridge_cors(
    mut resp: Response<RespBody>,
    origin: Option<&str>,
) -> Response<RespBody> {
    if let Some(o) = origin.filter(|o| is_allowed_bridge_origin(o)) {
        if let Ok(v) = hyper::header::HeaderValue::from_str(o) {
            resp.headers_mut().insert("access-control-allow-origin", v);
            resp.headers_mut()
                .insert("vary", hyper::header::HeaderValue::from_static("Origin"));
            resp.headers_mut().insert(
                "access-control-allow-headers",
                hyper::header::HeaderValue::from_static("content-type, x-world-token"),
            );
            resp.headers_mut().insert(
                "access-control-allow-methods",
                hyper::header::HeaderValue::from_static("GET, POST, DELETE, OPTIONS"),
            );
        }
    }
    resp
}

pub(super) fn bridge_resp(
    code: StatusCode,
    content_type: &str,
    body: Vec<u8>,
    origin: Option<&str>,
) -> Response<RespBody> {
    let resp = Response::builder()
        .status(code)
        .header("content-type", content_type)
        .header("cache-control", "no-store")
        .body(full_body(body))
        .unwrap();
    attach_bridge_cors(resp, origin)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bridge_security_guards_host_origin_token_and_approvals() {
        assert!(constant_time_eq(b"secret123", b"secret123"));
        assert!(!constant_time_eq(b"secret123", b"secret124"));
        assert!(!constant_time_eq(b"short", b"longer"));

        assert!(is_valid_loopback_host("127.0.0.1"));
        assert!(is_valid_loopback_host("127.0.0.1:47832"));
        assert!(is_valid_loopback_host("localhost"));
        assert!(is_valid_loopback_host("localhost:47832"));
        assert!(is_valid_loopback_host("[::1]"));
        assert!(is_valid_loopback_host("[::1]:47832"));
        assert!(!is_valid_loopback_host(""));
        assert!(!is_valid_loopback_host("evil.com"));
        assert!(!is_valid_loopback_host("evil.com:47832"));
        assert!(!is_valid_loopback_host("127.0.0.1.evil.com"));

        assert!(is_allowed_bridge_origin(
            "chrome-extension://fgomdnpmgomklndmdakfclkhklpnagka"
        ));
        assert!(is_allowed_bridge_origin("moz-extension://some-uuid"));
        assert!(is_allowed_bridge_origin("http://127.0.0.1:47832"));
        assert!(is_allowed_bridge_origin("http://localhost:47832"));
        assert!(!is_allowed_bridge_origin("https://evil.com"));
        assert!(!is_allowed_bridge_origin("http://evil.com"));
        assert!(!is_allowed_bridge_origin("http://127.0.0.1:47832/path"));

        assert!(is_allowed_tailscale_extension_origin(
            "chrome-extension://fgomdnpmgomklndmdakfclkhklpnagka"
        ));
        assert!(!is_allowed_tailscale_extension_origin(
            "chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
        ));
        assert!(!is_allowed_tailscale_extension_origin("https://evil.com"));

        assert!(is_approval_decision_path("/approvals/apr-123/approve"));
        assert!(is_approval_decision_path("/approvals/apr-123/deny"));
        assert!(!is_approval_decision_path("/approvals"));
        assert!(!is_approval_decision_path("/approvals/apr-123"));
    }
}
