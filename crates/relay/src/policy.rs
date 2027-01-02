//! Scoped bearer-token authorization policy for the relay.
//!
//! Policy lines are read from a local file (loaded at startup):
//!
//! ```text
//! # label token operations namespace-prefix track-prefix
//! demo relay-secret publish,subscribe moqumoqu *
//! ```
//!
//! - `operations` is a comma-separated list of `publish` and `subscribe`.
//! - `namespace-prefix` is `*` (any namespace) or slash-separated fields;
//!   every field must match the request namespace prefix.
//! - `track-prefix` is `*` (any track) or a byte prefix. Namespace-wide
//!   requests (`PUBLISH_NAMESPACE`, `SUBSCRIBE_NAMESPACE`, `SUBSCRIBE_TRACKS`)
//!   require `*` because they are not limited to one track.
//!
//! Multiple rules are allowed, so two tokens with the same scope can overlap
//! during rotation. An empty file is valid and denies every request.

use std::{
    path::Path,
    time::{Duration, Instant},
};

const MAX_POLICY_BYTES: u64 = 64 * 1024;
const MAX_RULES: usize = 128;
const MAX_LABEL_BYTES: usize = 64;
const MIN_TOKEN_BYTES: usize = 16;
const MAX_TOKEN_BYTES: usize = 256;
const MAX_TRACK_PREFIX_BYTES: usize = 128;
const MAX_NAMESPACE_FIELD_BYTES: usize = 128;
const AUTH_FAILURE_LOG_INTERVAL: Duration = Duration::from_secs(1);
/// Failed authorization requests allowed per session within the window
/// before the relay closes that session.
pub const MAX_AUTH_FAILURES: u32 = 8;
pub const AUTH_FAILURE_WINDOW: Duration = Duration::from_secs(5);

/// Per-session failed-authorization counter. Reaching the threshold asks the
/// caller to close the session; the window resets after `AUTH_FAILURE_WINDOW`.
#[derive(Debug, Default)]
pub struct AuthFailureWindow {
    started: Option<Instant>,
    failures: u32,
}

impl AuthFailureWindow {
    pub fn record(&mut self) -> bool {
        self.record_at(Instant::now())
    }

    pub fn record_at(&mut self, now: Instant) -> bool {
        match self.started {
            Some(started)
                if now.saturating_duration_since(started) < AUTH_FAILURE_WINDOW =>
            {
                self.failures = self.failures.saturating_add(1);
            }
            _ => {
                self.started = Some(now);
                self.failures = 1;
            }
        }
        self.failures >= MAX_AUTH_FAILURES
    }
}

/// Limits authorization-failure warnings to one per interval while counting
/// suppressed failures for the next emitted warning.
#[derive(Debug, Default)]
pub struct AuthFailureLog {
    last: Option<Instant>,
    suppressed: u64,
}

impl AuthFailureLog {
    pub fn record(&mut self) -> Option<u64> {
        self.record_at(Instant::now())
    }

    pub fn record_at(&mut self, now: Instant) -> Option<u64> {
        if self
            .last
            .is_some_and(|last| now.saturating_duration_since(last) < AUTH_FAILURE_LOG_INTERVAL)
        {
            self.suppressed = self.suppressed.saturating_add(1);
            return None;
        }
        self.last = Some(now);
        Some(std::mem::take(&mut self.suppressed))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operation {
    Publish,
    Subscribe,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Permissions {
    publish: bool,
    subscribe: bool,
}

impl Permissions {
    fn allows(self, operation: Operation) -> bool {
        match operation {
            Operation::Publish => self.publish,
            Operation::Subscribe => self.subscribe,
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
struct Rule {
    label: String,
    token: Vec<u8>,
    permissions: Permissions,
    /// `None` means any namespace.
    namespace_prefix: Option<Vec<Vec<u8>>>,
    /// `None` means any track.
    track_prefix: Option<Vec<u8>>,
}

impl Rule {
    fn permits(&self, operation: Operation, namespace: &[Vec<u8>], track: Option<&[u8]>) -> bool {
        if !self.permissions.allows(operation) {
            return false;
        }
        if let Some(prefix) = &self.namespace_prefix
            && (namespace.len() < prefix.len()
                || !namespace.iter().zip(prefix).all(|(field, expected)| field == expected))
        {
            return false;
        }
        match &self.track_prefix {
            None => true,
            Some(prefix) => track.is_some_and(|track| track.starts_with(prefix)),
        }
    }
}

/// Loaded relay authorization policy. With a policy loaded, requests without
/// a matching token and scope are denied.
#[derive(Clone, Default)]
pub struct AuthPolicy {
    rules: Vec<Rule>,
}

impl AuthPolicy {
    /// Reads and parses a policy file (bounded to 64 KiB). On Unix the file
    /// must be private to its owner (no group/other permission bits).
    pub fn load(path: &Path) -> Result<Self, String> {
        let metadata = std::fs::metadata(path)
            .map_err(|error| format!("cannot read auth file {}: {error}", path.display()))?;
        if !metadata.is_file() {
            return Err(format!(
                "auth file {} is not a regular file",
                path.display()
            ));
        }
        if metadata.len() > MAX_POLICY_BYTES {
            return Err(format!(
                "auth file {} exceeds {MAX_POLICY_BYTES} bytes",
                path.display()
            ));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if metadata.permissions().mode() & 0o077 != 0 {
                return Err(format!(
                    "auth file {} must not be accessible by other users (chmod 600)",
                    path.display()
                ));
            }
        }
        let text = std::fs::read_to_string(path)
            .map_err(|error| format!("cannot read auth file {}: {error}", path.display()))?;
        Self::parse(&text)
    }

    /// Parses policy text. Lines are `label token operations namespace track`.
    pub fn parse(text: &str) -> Result<Self, String> {
        if text.len() as u64 > MAX_POLICY_BYTES {
            return Err(format!("auth policy exceeds {MAX_POLICY_BYTES} bytes"));
        }
        let mut policy = Self::default();
        for (index, raw) in text.lines().enumerate() {
            let line_number = index + 1;
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let fields: Vec<&str> = line.split_ascii_whitespace().collect();
            if fields.len() != 5 {
                return Err(format!(
                    "auth policy line {line_number}: expected `label token operations namespace track`"
                ));
            }
            if policy.rules.len() >= MAX_RULES {
                return Err(format!("auth policy exceeds {MAX_RULES} rules"));
            }
            let rule = parse_rule(fields[0], fields[1], fields[2], fields[3], fields[4])
                .map_err(|error| format!("auth policy line {line_number}: {error}"))?;
            if policy.rules.iter().any(|existing| existing.label == rule.label) {
                return Err(format!(
                    "auth policy line {line_number}: duplicate label {:?}",
                    rule.label
                ));
            }
            if policy
                .rules
                .iter()
                .any(|existing| constant_time_eq(&existing.token, &rule.token))
            {
                return Err(format!(
                    "auth policy line {line_number}: duplicate token value"
                ));
            }
            policy.rules.push(rule);
        }
        Ok(policy)
    }

    /// Returns the matching rule's label when `token` has `operation` access
    /// to the namespace (and optional track). All rules are checked without
    /// early exit.
    pub fn authorize(
        &self,
        token: &[u8],
        operation: Operation,
        namespace: &[Vec<u8>],
        track: Option<&[u8]>,
    ) -> Option<&str> {
        let mut allowed: Option<&str> = None;
        for rule in &self.rules {
            let token_matches = constant_time_eq(token, &rule.token);
            let permits = rule.permits(operation, namespace, track);
            if token_matches && permits && allowed.is_none() {
                allowed = Some(&rule.label);
            }
        }
        allowed
    }

    pub fn rule_count(&self) -> usize {
        self.rules.len()
    }

    fn rule_for_token(&self, token: &[u8]) -> Option<&Rule> {
        self.rules
            .iter()
            .find(|rule| constant_time_eq(token, &rule.token))
    }

    /// True when `token` has the same rule (or is absent from both policies).
    /// Used on SIGHUP reload to close sessions whose token was removed or
    /// whose ACL changed, while leaving unaffected sessions connected.
    pub fn same_token_rule(&self, other: &Self, token: &[u8]) -> bool {
        self.rule_for_token(token) == other.rule_for_token(token)
    }
}

/// Parses the namespace prefix for explicit anonymous public viewing.
/// Unlike policy rules, wildcard or empty prefixes are not accepted.
pub fn parse_public_view_namespace(value: &str) -> Result<Vec<Vec<u8>>, String> {
    if value.is_empty() || value == "*" {
        return Err(
            "namespace prefix must be one or more `/`-separated visible ASCII fields".into(),
        );
    }
    let mut prefix = Vec::new();
    for field in value.split('/') {
        if field.is_empty()
            || field.len() > MAX_NAMESPACE_FIELD_BYTES
            || !field.bytes().all(|byte| byte.is_ascii_graphic())
        {
            return Err(format!(
                "namespace prefix fields must be 1-{MAX_NAMESPACE_FIELD_BYTES} visible ASCII bytes"
            ));
        }
        prefix.push(field.as_bytes().to_vec());
    }
    Ok(prefix)
}

fn parse_rule(
    label: &str,
    token: &str,
    operations: &str,
    namespace: &str,
    track: &str,
) -> Result<Rule, String> {
    if label.is_empty()
        || label.len() > MAX_LABEL_BYTES
        || !label
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
    {
        return Err("label must be 1-64 characters of [A-Za-z0-9_.-]".into());
    }
    if token.len() < MIN_TOKEN_BYTES || token.len() > MAX_TOKEN_BYTES {
        return Err(format!(
            "token must be {MIN_TOKEN_BYTES}-{MAX_TOKEN_BYTES} bytes"
        ));
    }
    if !token
        .bytes()
        .all(|byte| byte.is_ascii_graphic() && !byte.is_ascii_whitespace())
    {
        return Err("token must be visible non-whitespace ASCII".into());
    }
    let mut permissions = Permissions {
        publish: false,
        subscribe: false,
    };
    if operations.is_empty() {
        return Err("operations must not be empty".into());
    }
    for operation in operations.split(',') {
        match operation {
            "publish" => permissions.publish = true,
            "subscribe" => permissions.subscribe = true,
            other => {
                return Err(format!(
                    "unknown operation {other:?} (expected publish or subscribe)"
                ));
            }
        }
    }
    if !permissions.publish && !permissions.subscribe {
        return Err("operations must include publish or subscribe".into());
    }
    let namespace_prefix = if namespace == "*" {
        None
    } else {
        let mut prefix = Vec::new();
        for field in namespace.split('/') {
            if field.is_empty() || field.len() > MAX_NAMESPACE_FIELD_BYTES {
                return Err(format!(
                    "namespace prefix must be `*` or fields of 1-{MAX_NAMESPACE_FIELD_BYTES} visible ASCII bytes"
                ));
            }
            if !field.bytes().all(|byte| byte.is_ascii_graphic()) {
                return Err("namespace prefix must be visible ASCII".into());
            }
            prefix.push(field.as_bytes().to_vec());
        }
        Some(prefix)
    };
    let track_prefix = if track == "*" {
        None
    } else {
        if track.is_empty()
            || track.len() > MAX_TRACK_PREFIX_BYTES
            || !track.bytes().all(|byte| byte.is_ascii_graphic())
        {
            return Err(format!(
                "track prefix must be `*` or 1-{MAX_TRACK_PREFIX_BYTES} visible ASCII bytes"
            ));
        }
        Some(track.as_bytes().to_vec())
    };
    Ok(Rule {
        label: label.to_string(),
        token: token.as_bytes().to_vec(),
        permissions,
        namespace_prefix,
        track_prefix,
    })
}

fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    let max_len = left.len().max(right.len());
    let mut difference = left.len() ^ right.len();
    for index in 0..max_len {
        let left_byte = left.get(index).copied().unwrap_or(0);
        let right_byte = right.get(index).copied().unwrap_or(0);
        difference |= usize::from(left_byte ^ right_byte);
    }
    difference == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn namespace(fields: &[&str]) -> Vec<Vec<u8>> {
        fields.iter().map(|field| field.as_bytes().to_vec()).collect()
    }

    #[test]
    fn parses_scopes_and_denies_by_default() {
        let policy = AuthPolicy::parse(
            "# comment\n\
             radar radar-secret-0123456789 publish,subscribe moqumoqu video\n\
             audio audio-secret-0123456789 subscribe * audio\n",
        )
        .unwrap();
        assert_eq!(policy.rule_count(), 2);
        assert_eq!(
            policy.authorize(b"radar-secret-0123456789", Operation::Publish, &namespace(&["moqumoqu"]), Some(b"video")),
            Some("radar")
        );
        assert_eq!(
            policy.authorize(b"radar-secret-0123456789", Operation::Subscribe, &namespace(&["moqumoqu", "sub"]), Some(b"video-telemetry")),
            Some("radar")
        );
        assert_eq!(
            policy.authorize(b"radar-secret-0123456789", Operation::Subscribe, &namespace(&["moqumoqu"]), Some(b"audio")),
            None
        );
        assert_eq!(
            policy.authorize(b"radar-secret-0123456789", Operation::Publish, &namespace(&["other"]), Some(b"video")),
            None
        );
        assert_eq!(
            policy.authorize(b"radar-secret-0123456789", Operation::Publish, &namespace(&["moqumoqu"]), None),
            None
        );
        assert_eq!(
            policy.authorize(b"audio-secret-0123456789", Operation::Subscribe, &namespace(&["anything"]), Some(b"audio-track")),
            Some("audio")
        );
        assert_eq!(
            policy.authorize(b"audio-secret-0123456789", Operation::Publish, &namespace(&["anything"]), Some(b"audio")),
            None
        );
        assert_eq!(
            policy.authorize(b"wrong", Operation::Subscribe, &namespace(&["moqumoqu"]), Some(b"video")),
            None
        );
        assert_eq!(
            AuthPolicy::parse("").unwrap().authorize(b"anything", Operation::Subscribe, &namespace(&[]), Some(b"x")),
            None
        );
    }

    #[test]
    fn public_view_namespace_requires_concrete_fields() {
        assert_eq!(
            parse_public_view_namespace("moqumoqu").unwrap(),
            namespace(&["moqumoqu"])
        );
        assert_eq!(
            parse_public_view_namespace("club/room").unwrap(),
            namespace(&["club", "room"])
        );
        for invalid in ["", "*", "a//b", "/a", "a/", "a b"] {
            assert!(parse_public_view_namespace(invalid).is_err(), "{invalid:?}");
        }
    }

    #[test]
    fn wildcard_rule_allows_namespace_and_subscriptions() {
        let policy = AuthPolicy::parse("all token123-0123456789 publish,subscribe * *\n").unwrap();
        assert_eq!(
            policy.authorize(b"token123-0123456789", Operation::Publish, &namespace(&["moqumoqu"]), None),
            Some("all")
        );
        assert_eq!(
            policy.authorize(b"token123-0123456789", Operation::Subscribe, &namespace(&[]), None),
            Some("all")
        );
    }

    #[test]
    fn overlapping_rotation_tokens_both_work() {
        let old = AuthPolicy::parse("old old-token-0123456789 publish moqumoqu *\n").unwrap();
        let overlapping = AuthPolicy::parse(
            "old old-token-0123456789 publish moqumoqu *\nnew new-token-0123456789 publish moqumoqu *\n",
        )
        .unwrap();
        assert_eq!(
            overlapping.authorize(b"old-token-0123456789", Operation::Publish, &namespace(&["moqumoqu"]), Some(b"video")),
            Some("old")
        );
        assert_eq!(
            overlapping.authorize(b"new-token-0123456789", Operation::Publish, &namespace(&["moqumoqu"]), Some(b"video")),
            Some("new")
        );
        let rotated = AuthPolicy::parse("new new-token-0123456789 publish moqumoqu *\n").unwrap();
        assert_eq!(
            rotated.authorize(b"old-token-0123456789", Operation::Publish, &namespace(&["moqumoqu"]), Some(b"video")),
            None
        );
        assert_eq!(
            rotated.authorize(b"new-token-0123456789", Operation::Publish, &namespace(&["moqumoqu"]), Some(b"video")),
            Some("new")
        );
        assert_eq!(
            old.authorize(b"new-token-0123456789", Operation::Publish, &namespace(&["moqumoqu"]), Some(b"video")),
            None
        );
    }

    #[test]
    fn rejects_malformed_rules() {
        for bad in [
            "line-with-two-fields token",
            "label",
            "bad/label token publish * *",
            "label token * *",
            "label token publish,carrier * *",
            "label token publish moqumoqu//sub *",
            "label token publish moqumoqu/ video",
            "bad label with spaces",
            "same-label token1-0123456789 publish moqumoqu *\nsame-label token2-0123456789 publish moqumoqu *",
            "one shared-token-0123456789 publish moqumoqu *\ntwo shared-token-0123456789 subscribe moqumoqu *",
        ] {
            let result = AuthPolicy::parse(bad);
            if bad.starts_with("bad label") {
                // split_ascii_whitespace turns this into more than 5 fields.
                assert!(result.is_err(), "should reject {bad:?}");
                continue;
            }
            assert!(result.is_err(), "should reject {bad:?}");
        }
        assert!(AuthPolicy::parse("label token-0123456789ab publish moqumoqu *").is_ok());
        assert!(AuthPolicy::parse("label short-token publish * *").is_err());
        let long_token = format!("label {} publish * *", "x".repeat(MAX_TOKEN_BYTES + 1));
        assert!(AuthPolicy::parse(&long_token).is_err());
    }

    #[test]
    fn constant_time_equality_checks_content_and_length() {
        assert!(constant_time_eq(b"secret", b"secret"));
        assert!(!constant_time_eq(b"secret", b"secreT"));
        assert!(!constant_time_eq(b"secret", b"secret!"));
        assert!(!constant_time_eq(b"", b"x"));
        assert!(constant_time_eq(b"", b""));
    }

    #[test]
    fn token_rule_comparison_detects_removal_and_acl_changes() {
        let original =
            AuthPolicy::parse("old old-token-0123456789 publish,subscribe moqumoqu *\n").unwrap();
        let identical =
            AuthPolicy::parse("old old-token-0123456789 publish,subscribe moqumoqu *\n").unwrap();
        let extended = AuthPolicy::parse(
            "old old-token-0123456789 publish,subscribe moqumoqu *\nnew new-token-0123456789 publish * *\n",
        )
        .unwrap();
        let narrowed =
            AuthPolicy::parse("old old-token-0123456789 publish moqumoqu video\n").unwrap();
        let removed = AuthPolicy::parse("new new-token-0123456789 publish * *\n").unwrap();
        assert!(original.same_token_rule(&identical, b"old-token-0123456789"));
        assert!(original.same_token_rule(&extended, b"old-token-0123456789"));
        assert!(!original.same_token_rule(&narrowed, b"old-token-0123456789"));
        assert!(!original.same_token_rule(&removed, b"old-token-0123456789"));
        assert!(original.same_token_rule(&removed, b"unknown-token-0123456789"));
    }

    #[test]
    fn policy_limits_rule_count_and_size() {
        let valid: Vec<String> = (0..MAX_RULES)
            .map(|index| format!("rule{index} token-{index:012} subscribe * *"))
            .collect();
        assert!(AuthPolicy::parse(&valid.join("\n")).is_ok());

        let too_many: Vec<String> = (0..=MAX_RULES)
            .map(|index| format!("rule{index} token-{index:012} subscribe * *"))
            .collect();
        assert!(
            AuthPolicy::parse(&too_many.join("\n"))
                .err()
                .unwrap()
                .contains("exceeds")
        );
        let oversized = " ".repeat(MAX_POLICY_BYTES as usize + 1);
        assert!(
            AuthPolicy::parse(&oversized)
                .err()
                .unwrap()
                .contains("exceeds")
        );
    }

    #[test]
    fn authorization_failure_window_limits_and_resets() {
        let start = Instant::now();
        let mut window = AuthFailureWindow::default();
        for index in 1..MAX_AUTH_FAILURES {
            assert!(!window.record_at(start + Duration::from_millis(u64::from(index))));
        }
        assert!(window.record_at(start + Duration::from_millis(100)));
        assert!(window.record_at(start + Duration::from_millis(200)));
        assert!(!window.record_at(start + AUTH_FAILURE_WINDOW + Duration::from_millis(1)));
        assert!(!window.record_at(
            start + AUTH_FAILURE_WINDOW + Duration::from_millis(2)
        ));
    }

    #[cfg(unix)]
    #[test]
    fn load_requires_private_regular_file() {
        use std::os::unix::fs::PermissionsExt;

        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "moqumoqu-policy-load-{}-{}.txt",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::write(
            &path,
            "label token-0123456789ab publish,subscribe moqumoqu *\n",
        )
        .unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(
            AuthPolicy::load(&path)
                .err()
                .unwrap()
                .contains("chmod 600")
        );
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(AuthPolicy::load(&path).unwrap().rule_count(), 1);
        assert!(
            AuthPolicy::load(&path.parent().unwrap())
                .err()
                .unwrap()
                .contains("regular file")
        );
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn authorization_failure_log_suppresses_within_interval() {
        let start = Instant::now();
        let mut log = AuthFailureLog::default();
        assert_eq!(log.record_at(start), Some(0));
        assert_eq!(log.record_at(start + Duration::from_millis(100)), None);
        assert_eq!(log.record_at(start + Duration::from_millis(200)), None);
        assert_eq!(log.record_at(start + Duration::from_millis(300)), None);
        assert_eq!(
            log.record_at(start + AUTH_FAILURE_LOG_INTERVAL),
            Some(3)
        );
        assert_eq!(
            log.record_at(start + AUTH_FAILURE_LOG_INTERVAL + Duration::from_millis(1)),
            None
        );
        assert_eq!(
            log.record_at(start + AUTH_FAILURE_LOG_INTERVAL * 2),
            Some(1)
        );
    }
}
