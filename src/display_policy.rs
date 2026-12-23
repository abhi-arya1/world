//! Daemon-enforced Scoped Displays & Zero-Secret Handoff policy ("Break the Lethal Trifecta").
//!
//! Domain allowlists, approval-gated action matching, and sensitive-context detection
//! (passwords, 2FA/OTP, passkeys/WebAuthn, CAPTCHA).

use crate::types::ControlInfo;
use serde::{Deserialize, Serialize};

/// Per-display security policy enforced by the World daemon.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DisplayPolicy {
    /// Allowed HTTP(S) domains (exact, subdomain, or `*.example.com`). Empty = unrestricted.
    #[serde(default)]
    pub allow_domains: Vec<String>,
    /// Action keywords requiring explicit human approval (e.g. `payment`, `delete`, `send`).
    #[serde(default)]
    pub approve_actions: Vec<String>,
    /// Automatically hand control to the human when password, 2FA/OTP, passkey, or CAPTCHA UI is detected.
    #[serde(default)]
    pub redact_secrets: bool,
}

/// Signal emitted when a display enters a sensitive authentication or verification surface.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SensitiveSignal {
    /// Short machine-readable kind: `password`, `otp`, `webauthn`, or `captcha`.
    pub kind: String,
    /// Human-readable explanation of what triggered the handoff.
    pub reason: String,
}

impl DisplayPolicy {
    pub fn is_empty(&self) -> bool {
        self.allow_domains.is_empty() && self.approve_actions.is_empty() && !self.redact_secrets
    }

    /// Returns `true` if `target` is permitted by `allow_domains`.
    pub fn allows_url(&self, target: &str) -> bool {
        self.check_url(target).is_ok()
    }

    /// Validate a target URL against `allow_domains`.
    /// Empty `allow_domains`, `about:blank`, and non-HTTP(S) targets always return `Ok(())`.
    pub fn check_url(&self, target: &str) -> Result<(), String> {
        if self.allow_domains.is_empty() {
            return Ok(());
        }
        let trimmed = target.trim();
        if trimmed.eq_ignore_ascii_case("about:blank") {
            return Ok(());
        }
        let Some(host) = extract_http_host(trimmed) else {
            if strip_http_scheme(trimmed).is_some() {
                return Err(format!(
                    "policy blocked URL '{}': missing valid host (allowed domains: {})",
                    trimmed,
                    self.allow_domains.join(", ")
                ));
            }
            return Ok(());
        };

        if self.allow_domains.iter().any(|p| host_matches_pattern(&host, p)) {
            Ok(())
        } else {
            Err(format!(
                "policy blocked domain '{}': not in allowed domains [{}]",
                host,
                self.allow_domains.join(", ")
            ))
        }
    }

    /// Case-insensitive word/substring check against `approve_actions`.
    pub fn matches_approve_action(&self, text: &str) -> Option<String> {
        if self.approve_actions.is_empty() {
            return None;
        }
        let haystack = text.to_ascii_lowercase();
        if haystack.trim().is_empty() {
            return None;
        }
        for raw_action in &self.approve_actions {
            let needle = raw_action.trim().to_ascii_lowercase();
            if !needle.is_empty() && contains_action_keyword(&haystack, &needle) {
                return Some(raw_action.clone());
            }
        }
        None
    }
}

/// Extract lowercase host from an `http://` or `https://` URL (strips scheme, userinfo, port, path/query/fragment).
pub fn extract_http_host(target: &str) -> Option<String> {
    let rest = strip_http_scheme(target.trim())?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() {
        return None;
    }
    let host_port = authority.rsplit_once('@').map_or(authority, |(_, after)| after);
    if host_port.is_empty() {
        return None;
    }
    let host = if let Some(after_open) = host_port.strip_prefix('[') {
        after_open.split_once(']')?.0
    } else {
        host_port.split_once(':').map_or(host_port, |(h, _)| h)
    };
    let normalized = host.trim().trim_end_matches('.').to_ascii_lowercase();
    if normalized.is_empty() || normalized.contains(char::is_whitespace) {
        return None;
    }
    Some(normalized)
}

fn strip_http_scheme(s: &str) -> Option<&str> {
    if s.len() >= 7 && s[..7].eq_ignore_ascii_case("http://") {
        Some(&s[7..])
    } else if s.len() >= 8 && s[..8].eq_ignore_ascii_case("https://") {
        Some(&s[8..])
    } else {
        None
    }
}

fn normalize_domain_pattern(pattern: &str) -> Option<(String, bool)> {
    let mut p = pattern.trim().to_ascii_lowercase();
    if let Some(rest) = strip_http_scheme(&p) {
        p = rest.to_string();
    }
    if let Some(before) = p.split(['/', '?', '#']).next() {
        p = before.to_string();
    }
    let (wildcard, stripped) = match p.strip_prefix("*.") {
        Some(rest) => (true, rest.to_string()),
        None => (false, p),
    };
    let host = stripped.split_once(':').map_or(stripped.as_str(), |(h, _)| h);
    let clean = host.trim_matches('.').to_string();
    if clean.is_empty() { None } else { Some((clean, wildcard)) }
}

fn host_matches_pattern(host: &str, pattern: &str) -> bool {
    let Some((domain, wildcard)) = normalize_domain_pattern(pattern) else {
        return false;
    };
    let is_subdomain = host.len() > domain.len() + 1
        && host.ends_with(&domain)
        && host.as_bytes()[host.len() - domain.len() - 1] == b'.';
    if wildcard { is_subdomain } else { host == domain || is_subdomain }
}

fn contains_action_keyword(haystack: &str, needle: &str) -> bool {
    if !haystack.contains(needle) {
        return false;
    }
    if needle.contains(char::is_whitespace) || needle.len() >= 5 {
        return true;
    }
    let bytes = haystack.as_bytes();
    let mut start = 0;
    while let Some(pos) = haystack[start..].find(needle) {
        let abs = start + pos;
        if abs == 0 || !bytes[abs - 1].is_ascii_alphanumeric() {
            return true;
        }
        start = abs + needle.len();
        if start >= haystack.len() {
            break;
        }
    }
    false
}

/// Inspect URL, window title, and accessibility controls for password, 2FA/OTP, passkey/WebAuthn,
/// or CAPTCHA surfaces that warrant immediate Zero-Secret Handoff to the human.
pub fn detect_sensitive_context(
    url: Option<&str>,
    window_title: Option<&str>,
    controls: &[ControlInfo],
) -> Option<SensitiveSignal> {
    for c in controls {
        let role = c.role.to_ascii_lowercase();
        let name = c.name.to_ascii_lowercase();
        let sel = c.selector.as_deref().unwrap_or("").to_ascii_lowercase();

        if is_password_control(&role, &name, &sel) {
            return Some(SensitiveSignal {
                kind: "password".to_string(),
                reason: format!("password input detected (role='{}', name='{}')", c.role, c.name),
            });
        }
        if is_secret_financial_or_id_control(&name, &sel) {
            return Some(SensitiveSignal {
                kind: "secret".to_string(),
                reason: format!("sensitive credential/ID input detected (role='{}', name='{}')", c.role, c.name),
            });
        }
        if is_otp_text(&name) || is_otp_selector(&sel) {
            return Some(SensitiveSignal {
                kind: "otp".to_string(),
                reason: format!("2FA/OTP verification field detected ('{}')", c.name),
            });
        }
        if is_webauthn_text(&name) {
            return Some(SensitiveSignal {
                kind: "webauthn".to_string(),
                reason: format!("passkey/WebAuthn prompt detected ('{}')", c.name),
            });
        }
        if is_captcha_text(&name) || is_captcha_text(&sel) {
            return Some(SensitiveSignal {
                kind: "captcha".to_string(),
                reason: format!("CAPTCHA challenge detected ('{}')", c.name),
            });
        }
    }

    if let Some(title) = window_title {
        let t = title.to_ascii_lowercase();
        if is_webauthn_text(&t) {
            return Some(SensitiveSignal {
                kind: "webauthn".to_string(),
                reason: format!("passkey/WebAuthn dialog in window title ('{}')", title),
            });
        }
        if is_captcha_text(&t) {
            return Some(SensitiveSignal {
                kind: "captcha".to_string(),
                reason: format!("CAPTCHA challenge in window title ('{}')", title),
            });
        }
        if is_otp_text(&t) {
            return Some(SensitiveSignal {
                kind: "otp".to_string(),
                reason: format!("2FA/OTP prompt in window title ('{}')", title),
            });
        }
    }

    if let Some(u) = url {
        let lower = u.to_ascii_lowercase();
        if is_captcha_url(&lower) {
            return Some(SensitiveSignal {
                kind: "captcha".to_string(),
                reason: format!("CAPTCHA challenge URL detected ('{}')", u),
            });
        }
        if lower.contains("/webauthn") || lower.contains("passkey") {
            return Some(SensitiveSignal {
                kind: "webauthn".to_string(),
                reason: format!("passkey/WebAuthn URL detected ('{}')", u),
            });
        }
        if lower.contains("/2fa")
            || lower.contains("/two-factor")
            || lower.contains("/totp")
            || lower.contains("/mfa")
        {
            return Some(SensitiveSignal {
                kind: "otp".to_string(),
                reason: format!("2FA/MFA verification URL detected ('{}')", u),
            });
        }
    }

    None
}

fn is_password_control(role: &str, name: &str, selector: &str) -> bool {
    role.contains("password")
        || role.contains("securetext")
        || role.contains("secure_text")
        || selector.contains("type=\"password\"")
        || selector.contains("type='password'")
        || selector.contains("[type=password]")
        || name.contains("password")
        || name.contains("passcode")
}

fn is_secret_financial_or_id_control(name: &str, selector: &str) -> bool {
    has_word(name, "cvv")
        || has_word(name, "cvc")
        || has_word(name, "ssn")
        || name.contains("social security")
        || selector.contains("cvv")
        || selector.contains("cvc")
        || selector.contains("ssn")
}

fn is_otp_text(text: &str) -> bool {
    text.contains("two-factor")
        || text.contains("2-factor")
        || text.contains("2fa")
        || text.contains("one-time")
        || text.contains("verification code")
        || text.contains("security code")
        || text.contains("authenticator code")
        || text.contains("6-digit code")
        || text.contains("enter code")
        || has_word(text, "otp")
        || has_word(text, "totp")
        || has_word(text, "mfa")
}

fn is_otp_selector(selector: &str) -> bool {
    selector.contains("one-time-code")
        || selector.contains("totp")
        || selector.contains("otp")
        || selector.contains("2fa")
}

fn is_webauthn_text(text: &str) -> bool {
    text.contains("passkey")
        || text.contains("webauthn")
        || text.contains("security key")
        || text.contains("touch id")
        || text.contains("face id")
        || text.contains("use your device to sign in")
}

fn is_captcha_text(text: &str) -> bool {
    text.contains("captcha")
        || text.contains("recaptcha")
        || text.contains("hcaptcha")
        || text.contains("turnstile")
        || text.contains("i'm not a robot")
        || text.contains("i am not a robot")
        || text.contains("verify you are human")
}

fn is_captcha_url(url: &str) -> bool {
    url.contains("recaptcha")
        || url.contains("hcaptcha")
        || url.contains("challenges.cloudflare.com")
        || url.contains("/captcha")
}

fn has_word(haystack: &str, word: &str) -> bool {
    let bytes = haystack.as_bytes();
    let mut start = 0;
    while let Some(pos) = haystack[start..].find(word) {
        let abs = start + pos;
        let end = abs + word.len();
        let left_ok = abs == 0 || !bytes[abs - 1].is_ascii_alphanumeric();
        let right_ok = end == bytes.len() || !bytes[end].is_ascii_alphanumeric();
        if left_ok && right_ok {
            return true;
        }
        start = end;
        if start >= haystack.len() {
            break;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctrl(role: &str, name: &str, selector: Option<&str>) -> ControlInfo {
        ControlInfo {
            id: "e1".to_string(),
            role: role.to_string(),
            name: name.to_string(),
            enabled: true,
            focused: false,
            bounds: None,
            selector: selector.map(|s| s.to_string()),
        }
    }

    #[test]
    fn empty_policy_allows_everything() {
        let p = DisplayPolicy::default();
        assert!(p.is_empty());
        assert!(p.check_url("https://anything.example.com/path").is_ok());
        assert!(p.check_url("about:blank").is_ok());
    }

    #[test]
    fn allow_domains_exact_subdomain_wildcard_and_ports() {
        let p = DisplayPolicy {
            allow_domains: vec!["stripe.com".to_string(), "*.github.com".to_string()],
            ..Default::default()
        };
        assert!(!p.is_empty());
        assert!(p.check_url("https://stripe.com/payments").is_ok());
        assert!(p.check_url("https://dashboard.stripe.com:443/v1?x=1#top").is_ok());
        assert!(p.check_url("http://user:pass@api.dashboard.stripe.com:8080/test").is_ok());
        assert!(p.check_url("https://api.github.com/repos").is_ok());
        assert!(p.check_url("https://a.b.github.com/").is_ok());
        assert!(p.check_url("https://github.com/").is_err());
        assert!(p.check_url("about:blank").is_ok());
        assert!(p.check_url("Calculator").is_ok());
    }

    #[test]
    fn allow_domains_rejects_spoofed_suffix_and_unlisted() {
        let p = DisplayPolicy {
            allow_domains: vec!["stripe.com".to_string(), "*.github.com".to_string()],
            ..Default::default()
        };
        let err = p.check_url("https://evilstripe.com/login").unwrap_err();
        assert!(err.contains("evilstripe.com") && err.contains("stripe.com"), "got: {err}");
        assert!(p.check_url("https://evilgithub.com/").is_err());
        assert!(p.check_url("https://stripe.com.evil.org/").is_err());
        assert!(p.check_url("https://example.com/").is_err());
    }

    #[test]
    fn detect_sensitive_context_identifies_all_four_kinds() {
        let pw = detect_sensitive_context(
            Some("https://app.example.com/login"),
            Some("Sign in"),
            &[ctrl("textfield", "Password", Some("input[type=\"password\"]"))],
        )
        .expect("password");
        assert_eq!(pw.kind, "password");

        let otp = detect_sensitive_context(
            Some("https://app.example.com/verify"),
            Some("Verify"),
            &[ctrl("textbox", "Enter 6-digit verification code", None)],
        )
        .expect("otp");
        assert_eq!(otp.kind, "otp");

        let webauthn = detect_sensitive_context(
            Some("https://github.com/session"),
            Some("Sign in with a passkey"),
            &[],
        )
        .expect("webauthn");
        assert_eq!(webauthn.kind, "webauthn");

        let captcha = detect_sensitive_context(
            Some("https://challenges.cloudflare.com/cdn-cgi/challenge"),
            Some("Just a moment..."),
            &[],
        )
        .expect("captcha");
        assert_eq!(captcha.kind, "captcha");

        assert!(detect_sensitive_context(
            Some("https://docs.example.com/guide"),
            Some("Getting Started"),
            &[ctrl("button", "Next page", None)],
        )
        .is_none());
    }

    #[test]
    fn matches_approve_action_case_insensitive_and_safe() {
        let p = DisplayPolicy {
            approve_actions: vec!["payment".into(), "delete".into(), "pay".into(), "send".into()],
            ..Default::default()
        };
        assert_eq!(p.matches_approve_action("Confirm Payment $50"), Some("payment".into()));
        assert_eq!(p.matches_approve_action("DELETE repository"), Some("delete".into()));
        assert_eq!(p.matches_approve_action("Pay now"), Some("pay".into()));
        assert_eq!(p.matches_approve_action("Send wire transfer"), Some("send".into()));
        assert_eq!(p.matches_approve_action("Open display settings"), None);
        assert_eq!(p.matches_approve_action("Save draft"), None);
    }

    #[test]
    fn detect_sensitive_context_catches_password_role_and_cvv_ssn() {
        // CDP input[type="password"] has role="password" even with blank name
        let pw_role = detect_sensitive_context(
            Some("https://example.com/auth"),
            Some("Account"),
            &[ctrl("password", "", Some("#secret"))],
        )
        .expect("password role should trigger");
        assert_eq!(pw_role.kind, "password");

        // macOS AXSecureTextField
        let mac_pw = detect_sensitive_context(
            None,
            Some("Login"),
            &[ctrl("AXSecureTextField", "", None)],
        )
        .expect("AXSecureTextField should trigger");
        assert_eq!(mac_pw.kind, "password");

        // CVV / SSN inputs
        let cvv = detect_sensitive_context(
            Some("https://checkout.example.com"),
            Some("Checkout"),
            &[ctrl("textbox", "Card CVV", Some(r#"input[name="cvv"]"#))],
        )
        .expect("CVV should trigger");
        assert_eq!(cvv.kind, "secret");

        let ssn = detect_sensitive_context(
            None,
            Some("Tax Form"),
            &[ctrl("textbox", "Social Security Number", None)],
        )
        .expect("SSN should trigger");
        assert_eq!(ssn.kind, "secret");
    }
}
