use regex::{Captures, Regex};
use std::borrow::Cow;
use std::panic::{self, AssertUnwindSafe};
use std::sync::OnceLock;

pub const HISTORY_OUTPUT_MAX_BYTES: usize = 64 * 1024;
pub const HISTORY_COMMAND_MAX_BYTES: usize = 16 * 1024;
pub const BINARY_OUTPUT_PLACEHOLDER: &str = "[BINARY OUTPUT OMITTED]";
pub const MASKING_ERROR_PLACEHOLDER: &str = "[MASKING_ERROR_OUTPUT_OMITTED]";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MaskResult {
    pub masked_text: String,
    pub redaction_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SanitizedHistoryText {
    pub text: String,
    pub truncated: bool,
    pub redaction_count: usize,
}

struct CompiledRules {
    osc_seq: Regex,
    dcs_apc_seq: Regex,
    csi_seq: Regex,
    esc_two: Regex,
    private_key_block: Regex,
    unclosed_private_key_block: Regex,
    bearer_token: Regex,
    http_basic_auth: Regex,
    http_cookie_header: Regex,
    aws_secret_key: Regex,
    aws_key: Regex,
    github_token: Regex,
    ai_api_key: Regex,
    developer_token: Regex,
    slack_token: Regex,
    google_api_key: Regex,
    jwt: Regex,
    url_credentials: Regex,
    key_value_secret: Regex,
}

static RULES: OnceLock<CompiledRules> = OnceLock::new();

fn rules() -> &'static CompiledRules {
    RULES.get_or_init(|| CompiledRules {
        osc_seq: Regex::new(r"\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)").expect("valid osc_seq regex"),
        dcs_apc_seq: Regex::new(r"\x1b[_PX^][^\x1b]*(?:\x1b\\|\x07)")
            .expect("valid dcs_apc_seq regex"),
        csi_seq: Regex::new(r"\x1b\[[0-?]*[ -/]*[@-~]").expect("valid csi_seq regex"),
        esc_two: Regex::new(r"\x1b[@-Z\\^_-]").expect("valid esc_two regex"),
        private_key_block: Regex::new(
            r"(?s)-----BEGIN (?:[A-Z0-9_-]+\s+)?PRIVATE KEY-----.*?-----END (?:[A-Z0-9_-]+\s+)?PRIVATE KEY-----",
        )
        .expect("valid private_key_block regex"),
        unclosed_private_key_block: Regex::new(
            r"(?s)-----BEGIN (?:[A-Z0-9_-]+\s+)?PRIVATE KEY-----[^\x07\x1b]*",
        )
        .expect("valid unclosed_private_key_block regex"),
        bearer_token: Regex::new(r"(?i)\b(Bearer\s+)([A-Za-z0-9_.+/=-]{16,})\b")
            .expect("valid bearer_token regex"),
        http_basic_auth: Regex::new(
            r"(?i)\b((?:Proxy-)?Authorization\s*:\s*Basic\s+)([A-Za-z0-9+/=]{8,})",
        )
        .expect("valid http_basic_auth regex"),
        http_cookie_header: Regex::new(r"(?im)^((?:Set-)?Cookie\s*:\s*)([^\r\n\x07\x1b]+)")
            .expect("valid http_cookie_header regex"),
        aws_secret_key: Regex::new(
            r#"(?i)(AWS_SECRET_ACCESS_KEY\s*[:=]\s*["']?)([A-Za-z0-9/+=]{40})(["']?)"#,
        )
        .expect("valid aws_secret_key regex"),
        aws_key: Regex::new(r"\b(AKIA[0-9A-Z]{16})\b").expect("valid aws_key regex"),
        github_token: Regex::new(
            r"\b(github_pat_[A-Za-z0-9_]{22,255}|gh[pousr]_[A-Za-z0-9_]{36,255})\b",
        )
        .expect("valid github_token regex"),
        ai_api_key: Regex::new(r"\b(sk-(?:proj-|admin-|ant-)?[A-Za-z0-9_-]{32,160})\b")
            .expect("valid ai_api_key regex"),
        developer_token: Regex::new(
            r"\b((?:npm_[A-Za-z0-9]{30,}|pypi-[A-Za-z0-9_-]{30,}|glpat-[A-Za-z0-9_-]{20,}|hf_[A-Za-z0-9]{25,}|(?:sk|rk)_(?:live|test)_[A-Za-z0-9]{20,}|sbp_[A-Za-z0-9]{30,}))\b",
        )
        .expect("valid developer_token regex"),
        slack_token: Regex::new(r"\b(xox[baprs]-[0-9]{10,13}-[0-9]{10,13}[a-zA-Z0-9-]*)\b")
            .expect("valid slack_token regex"),
        google_api_key: Regex::new(r"\b(AIza[0-9A-Za-z_-]{30,40})\b")
            .expect("valid google_api_key regex"),
        jwt: Regex::new(
            r"\b(eyJ[A-Za-z0-9_=-]{10,}\.eyJ[A-Za-z0-9_=-]{10,}\.[A-Za-z0-9_.+/=-]{10,})\b",
        )
        .expect("valid jwt regex"),
        url_credentials: Regex::new(
            r#"(?i)\b((?:https?|postgres(?:ql)?|mysql|mariadb|rediss?|mongodb(?:\+srv)?|amqps?|s?ftp)://)([^\s/@:'"]*:)?([^\s/@'"\x00-\x1f\x7f]{4,})@"#,
        )
        .expect("valid url_credentials regex"),
        key_value_secret: Regex::new(
            r#"(?i)\b((?:[A-Za-z0-9]+[_-])*(?:secret|api[_-]?key|private[_-]?key|auth[_-]?token|access[_-]?token|refresh[_-]?token|session[_-]?token|bot[_-]?token|oauth[_-]?token|password|passwd|token|credentials?|base[_-]?key)(?:[_-][A-Za-z0-9]+)*\s*[:=]\s*["']?)([^\s"'\x00-\x1f\x7f]{8,})(["']?)"#,
        )
        .expect("valid key_value_secret regex"),
    })
}

fn already_redacted(val: &str) -> bool {
    val.contains("[REDACTED") || val.contains('•')
}

fn strip_disallowed_control_chars(s: &str) -> String {
    s.chars()
        .filter(|&ch| {
            let code = ch as u32;
            code >= 0x20 && code != 0x7f || ch == '\n' || ch == '\t'
        })
        .collect()
}

fn is_likely_binary(stripped: &str) -> bool {
    let bytes = stripped.as_bytes();
    if bytes.len() < 64 {
        return false;
    }
    if bytes.contains(&0) {
        return true;
    }
    let ctrl_count = bytes
        .iter()
        .filter(|&&b| (b < 0x20 && !matches!(b, b'\n' | b'\r' | b'\t')) || b == 0x7f)
        .count();
    ctrl_count * 4 > bytes.len()
}

fn normalize_cr_overwrites(s: &str) -> String {
    let lf = s.replace("\r\n", "\n");
    let has_trailing_newline = lf.ends_with('\n');
    let mut lines: Vec<&str> = lf.split('\n').collect();
    if has_trailing_newline && lines.last() == Some(&"") {
        lines.pop();
    }

    let mut out = String::with_capacity(lf.len());
    for (idx, line) in lines.iter().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        if line.contains('\r') {
            let resolved = line.rsplit('\r').find(|seg| !seg.is_empty()).unwrap_or("");
            out.push_str(resolved);
        } else {
            out.push_str(line);
        }
    }
    if has_trailing_newline {
        out.push('\n');
    }
    out
}

/// Normalizes terminal output prior to history secret masking:
/// strips OSC/DCS/APC/CSI/ESC escape sequences, rejects binary dumps as a
/// placeholder, resolves `\r` progress overwrites, and removes remaining
/// disallowed ASCII control characters while preserving UTF-8 text.
pub fn normalize_terminal_output(raw: &str) -> (String, bool) {
    if raw.is_empty() {
        return (String::new(), false);
    }

    let r = rules();
    let s1 = r.osc_seq.replace_all(raw, "");
    let s2 = r.dcs_apc_seq.replace_all(&s1, "");
    let s3 = r.csi_seq.replace_all(&s2, "");
    let stripped = r.esc_two.replace_all(&s3, "");

    if is_likely_binary(&stripped) {
        return (BINARY_OUTPUT_PLACEHOLDER.to_string(), true);
    }

    let cr_normalized = normalize_cr_overwrites(&stripped);
    let cleaned = strip_disallowed_control_chars(&cr_normalized);
    (cleaned, false)
}

fn apply_rule<'a>(
    text: Cow<'a, str>,
    re: &Regex,
    redaction_count: &mut usize,
    mut replacer: impl FnMut(&Captures<'_>) -> Option<String>,
) -> Cow<'a, str> {
    if !re.is_match(&text) {
        return text;
    }
    let replaced = re.replace_all(&text, |caps: &Captures<'_>| {
        if let Some(replacement) = replacer(caps) {
            *redaction_count += 1;
            replacement
        } else {
            caps[0].to_string()
        }
    });
    Cow::Owned(replaced.into_owned())
}

/// Redacts all configured credential/secret patterns in linear regex passes.
pub fn mask_all(text: &str) -> MaskResult {
    if text.is_empty() {
        return MaskResult {
            masked_text: String::new(),
            redaction_count: 0,
        };
    }

    let r = rules();
    let mut current: Cow<'_, str> = Cow::Borrowed(text);
    let mut count = 0usize;

    current = apply_rule(current, &r.private_key_block, &mut count, |_| {
        Some("[REDACTED_PRIVATE_KEY_BLOCK]".to_string())
    });

    current = apply_rule(current, &r.unclosed_private_key_block, &mut count, |_| {
        Some("[REDACTED_PRIVATE_KEY_BLOCK]".to_string())
    });

    current = apply_rule(current, &r.bearer_token, &mut count, |caps| {
        let val = caps.get(2).map(|m| m.as_str()).unwrap_or("");
        if already_redacted(val) {
            return None;
        }
        let prefix = caps.get(1).map(|m| m.as_str()).unwrap_or("");
        Some(format!("{}[REDACTED_BEARER_TOKEN]", prefix))
    });

    current = apply_rule(current, &r.http_basic_auth, &mut count, |caps| {
        let val = caps.get(2).map(|m| m.as_str()).unwrap_or("");
        if already_redacted(val) {
            return None;
        }
        let prefix = caps.get(1).map(|m| m.as_str()).unwrap_or("");
        Some(format!("{}[REDACTED_BASIC_AUTH]", prefix))
    });

    current = apply_rule(current, &r.http_cookie_header, &mut count, |caps| {
        let val = caps.get(2).map(|m| m.as_str()).unwrap_or("");
        if val.contains("[REDACTED_COOKIE]") {
            return None;
        }
        let prefix = caps.get(1).map(|m| m.as_str()).unwrap_or("");
        Some(format!("{}[REDACTED_COOKIE]", prefix))
    });

    current = apply_rule(current, &r.aws_secret_key, &mut count, |caps| {
        let val = caps.get(2).map(|m| m.as_str()).unwrap_or("");
        if already_redacted(val) {
            return None;
        }
        let prefix = caps.get(1).map(|m| m.as_str()).unwrap_or("");
        let suffix = caps.get(3).map(|m| m.as_str()).unwrap_or("");
        Some(format!("{}••••••••[REDACTED_AWS_SECRET]{}", prefix, suffix))
    });

    current = apply_rule(current, &r.aws_key, &mut count, |caps| {
        let key = caps.get(1).map(|m| m.as_str()).unwrap_or("");
        let mask_len = key.len().saturating_sub(4).max(4);
        Some(format!("AKIA{}", "•".repeat(mask_len)))
    });

    current = apply_rule(current, &r.github_token, &mut count, |caps| {
        let tok = caps.get(1).map(|m| m.as_str()).unwrap_or("");
        if tok.starts_with("github_pat_") {
            Some(format!("github_pat_{}[REDACTED_GH_TOKEN]", "•".repeat(16)))
        } else {
            let prefix: String = tok.chars().take(4).collect();
            Some(format!("{}{}[REDACTED_GH_TOKEN]", prefix, "•".repeat(16)))
        }
    });

    current = apply_rule(current, &r.ai_api_key, &mut count, |caps| {
        let key = caps.get(1).map(|m| m.as_str()).unwrap_or("");
        let prefix = if key.starts_with("sk-proj-") {
            "sk-proj-"
        } else if key.starts_with("sk-admin-") {
            "sk-admin-"
        } else if key.starts_with("sk-ant-") {
            "sk-ant-"
        } else {
            "sk-"
        };
        Some(format!("{}{}[REDACTED_AI_KEY]", prefix, "•".repeat(12)))
    });

    current = apply_rule(current, &r.developer_token, &mut count, |_| {
        Some("[REDACTED_DEV_TOKEN]".to_string())
    });

    current = apply_rule(current, &r.slack_token, &mut count, |_| {
        Some("xox••••••••[REDACTED_SLACK_TOKEN]".to_string())
    });

    current = apply_rule(current, &r.google_api_key, &mut count, |_| {
        Some("AIza••••••••[REDACTED_GOOGLE_KEY]".to_string())
    });

    current = apply_rule(current, &r.jwt, &mut count, |_| {
        Some("[REDACTED_JWT]".to_string())
    });

    current = apply_rule(current, &r.url_credentials, &mut count, |caps| {
        let user_part = match caps.get(2) {
            Some(m) if !m.as_str().is_empty() => m.as_str(),
            _ => return None,
        };
        let secret_part = caps.get(3).map(|m| m.as_str()).unwrap_or("");
        if already_redacted(secret_part) {
            return None;
        }
        let scheme = caps.get(1).map(|m| m.as_str()).unwrap_or("");
        Some(format!("{}{}[REDACTED_URL_CREDENTIAL]@", scheme, user_part))
    });

    current = apply_rule(current, &r.key_value_secret, &mut count, |caps| {
        let val = caps.get(2).map(|m| m.as_str()).unwrap_or("");
        if already_redacted(val) {
            return None;
        }
        let prefix = caps.get(1).map(|m| m.as_str()).unwrap_or("");
        let suffix = caps.get(3).map(|m| m.as_str()).unwrap_or("");
        Some(format!("{}••••••••[REDACTED]{}", prefix, suffix))
    });

    MaskResult {
        masked_text: current.into_owned(),
        redaction_count: count,
    }
}

/// Checks if the provided text contains unmasked sensitive credentials.
pub fn has_secrets(text: &str) -> bool {
    if text.is_empty() {
        return false;
    }
    mask_all(text).redaction_count > 0
}

fn clamp_tail_utf8(s: &str, max_bytes: usize) -> (String, bool) {
    if s.len() <= max_bytes {
        return (s.to_string(), false);
    }
    let mut start = s.len() - max_bytes;
    while start < s.len() && !s.is_char_boundary(start) {
        start += 1;
    }
    (s[start..].to_string(), true)
}

fn clamp_head_utf8(s: &str, max_bytes: usize) -> (String, bool) {
    if s.len() <= max_bytes {
        return (s.to_string(), false);
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    (s[..end].to_string(), true)
}

/// Sanitizes command output prior to history persistence (`D-P0-07` Step 2.4):
/// ① normalize ANSI/`\r`/binary, ② mask entire text, ③ clamp tail to 64 KB on UTF-8 boundaries.
/// Fail-closed: if any unexpected panic occurs, raw output is never returned.
pub fn sanitize_output_for_history(raw: &str) -> SanitizedHistoryText {
    match panic::catch_unwind(AssertUnwindSafe(|| {
        if raw.is_empty() {
            return SanitizedHistoryText {
                text: String::new(),
                truncated: false,
                redaction_count: 0,
            };
        }

        let (normalized, was_binary) = normalize_terminal_output(raw);
        if was_binary {
            return SanitizedHistoryText {
                text: normalized,
                truncated: true,
                redaction_count: 0,
            };
        }

        let masked = mask_all(&normalized);
        let (clamped, clamped_truncated) =
            clamp_tail_utf8(&masked.masked_text, HISTORY_OUTPUT_MAX_BYTES);

        SanitizedHistoryText {
            text: clamped,
            truncated: clamped_truncated,
            redaction_count: masked.redaction_count,
        }
    })) {
        Ok(res) => res,
        Err(_) => SanitizedHistoryText {
            text: MASKING_ERROR_PLACEHOLDER.to_string(),
            truncated: true,
            redaction_count: 1,
        },
    }
}

/// Sanitizes a command line prior to history / audit persistence (`D-P0-07` Step 2.4):
/// strips disallowed control characters, masks full command, and clamps head to 16 KB.
/// Fail-closed: never returns raw command on panic.
pub fn sanitize_command_for_history(raw: &str) -> SanitizedHistoryText {
    match panic::catch_unwind(AssertUnwindSafe(|| {
        if raw.is_empty() {
            return SanitizedHistoryText {
                text: String::new(),
                truncated: false,
                redaction_count: 0,
            };
        }

        let cleaned = strip_disallowed_control_chars(&raw.replace("\r\n", "\n"));
        let masked = mask_all(&cleaned);
        let (clamped, truncated) = clamp_head_utf8(&masked.masked_text, HISTORY_COMMAND_MAX_BYTES);

        SanitizedHistoryText {
            text: clamped,
            truncated,
            redaction_count: masked.redaction_count,
        }
    })) {
        Ok(res) => res,
        Err(_) => SanitizedHistoryText {
            text: MASKING_ERROR_PLACEHOLDER.to_string(),
            truncated: true,
            redaction_count: 1,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_gh_classic() -> String {
        format!("ghp_{}", "AbCdEf123456".repeat(3))
    }

    fn mk_gh_fine() -> String {
        format!("github_pat_{}_{}", "11ABCD12345", "a".repeat(60))
    }

    fn mk_aws_secret() -> String {
        format!("wJalrXUtnFEMI/K7MDENG/bPxRfiCY{}", "EXAMPLETEN")
    }

    fn mk_sk_proj() -> String {
        format!("sk-proj-{}", "a1b2c3d4".repeat(6))
    }

    fn mk_jwt() -> String {
        format!(
            "{}.{}.{}",
            "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9",
            "eyJzdWIiOiIxMjM0NTY3ODkwIiwibmFtZSI6IkpvaG4ifQ",
            "SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c"
        )
    }

    #[test]
    fn test_mask_all_rules_and_idempotency() {
        let gh_classic = mk_gh_classic();
        let gh_fine = mk_gh_fine();
        let aws_secret = mk_aws_secret();
        let aws_key = format!("AKIA{}", "IOSFODNN7EXAMPLE");
        let sk_proj = mk_sk_proj();
        let slack = format!(
            "xoxb-{}-{}-{}",
            "123456789012", "1234567890123", "abcdefghij123456"
        );
        let google = format!("AIza{}", "SyD-1234567890abcdefgHIJK1234567");
        let bearer = format!("my_{}", "secret_bearer_token_123456");
        let basic_auth = format!("{}=", "dXNlcjpzZWNyZXRwYXNzd29yZA");
        let npm_tok = format!("npm_{}", "A1B2C3D4E5".repeat(4));
        let pypi_tok = format!("pypi-{}", "AgEIcHlwaS5vcmcC".repeat(2));
        let glpat_tok = format!("glpat-{}", "12345abcde".repeat(2));
        let hf_tok = format!("hf_{}", "abcdefghij".repeat(3));
        let stripe_tok = format!("sk_live_{}", "1234567890abcdef".repeat(2));
        let supa_tok = format!("sbp_{}", "1234567890abcdef".repeat(2));
        let jwt = mk_jwt();
        let db_url = format!(
            "{}://{}:{}@db.local:5432/prod",
            "postgres", "admin", "super_db_pass_99"
        );
        let redis_url = format!("{}://:{}@127.0.0.1:6379/0", "redis", "redis_pass_secret");
        let https_url = format!(
            "{}://{}:{}@git.local/repo.git",
            "https", "alice", "alice_secret_pw"
        );
        let pem_begin = format!("{}BEGIN", "-----");
        let pem_end = format!("{}END", "-----");

        let sample = format!(
            concat!(
                "AWS_ACCESS_KEY_ID={} AWS_SECRET_ACCESS_KEY={}\n",
                "GH={} FINE={}\n",
                "AI={}\n",
                "SLACK={}\n",
                "GOOGLE={}\n",
                "Authorization: Bearer {}\n",
                "Authorization: Basic {}\n",
                "Cookie: session_id=supersecretcookieval; theme=dark\n",
                "Set-Cookie: sid=anothersecretcookieval; HttpOnly\n",
                "NPM={} PYPI={} GL={} HF={} STRIPE={} SBP={}\n",
                "JWT={}\n",
                "DB={}\n",
                "REDIS={}\n",
                "HTTPS={}\n",
                "api_key=\"custom_api_key_99887766\"\n",
                "{} OPENSSH PRIVATE KEY-----\nabc123\n{} OPENSSH PRIVATE KEY-----\n",
                "{} RSA PRIVATE KEY-----\ntruncated_unclosed_key_material_xyz"
            ),
            aws_key,
            aws_secret,
            gh_classic,
            gh_fine,
            sk_proj,
            slack,
            google,
            bearer,
            basic_auth,
            npm_tok,
            pypi_tok,
            glpat_tok,
            hf_tok,
            stripe_tok,
            supa_tok,
            jwt,
            db_url,
            redis_url,
            https_url,
            pem_begin,
            pem_end,
            pem_begin,
        );

        assert!(has_secrets(&sample));
        let res = mask_all(&sample);
        assert!(res.redaction_count >= 18);

        for leaked in [
            &aws_key,
            &aws_secret,
            &gh_classic,
            &gh_fine,
            &sk_proj,
            &slack,
            &google,
            &bearer,
            &basic_auth,
            &npm_tok,
            &pypi_tok,
            &glpat_tok,
            &hf_tok,
            &stripe_tok,
            &supa_tok,
            &jwt,
            "supersecretcookieval",
            "anothersecretcookieval",
            "super_db_pass_99",
            "redis_pass_secret",
            "alice_secret_pw",
            "custom_api_key_99887766",
            "abc123",
            "truncated_unclosed_key_material_xyz",
        ] {
            assert!(
                !res.masked_text.contains(leaked),
                "secret leaked after masking: {}",
                leaked
            );
        }

        assert!(res.masked_text.contains("[REDACTED_PRIVATE_KEY_BLOCK]"));
        assert!(res.masked_text.contains("[REDACTED_BEARER_TOKEN]"));
        assert!(res.masked_text.contains("[REDACTED_BASIC_AUTH]"));
        assert!(res.masked_text.contains("[REDACTED_COOKIE]"));
        assert!(res.masked_text.contains("[REDACTED_DEV_TOKEN]"));
        assert!(res.masked_text.contains("[REDACTED_JWT]"));
        assert!(res.masked_text.contains("[REDACTED_URL_CREDENTIAL]"));

        // Idempotency: re-masking already masked text yields 0 redactions
        let second = mask_all(&res.masked_text);
        assert_eq!(second.redaction_count, 0);
        assert_eq!(second.masked_text, res.masked_text);
        assert!(!has_secrets(&res.masked_text));
    }

    #[test]
    fn test_ansi_and_cr_normalization_prevents_secret_evasion() {
        let gh = mk_gh_classic();
        let (part1, part2) = gh.split_at(8);
        let colored = format!(
            "progress 10%\r\x1b[31m{}{}\x1b[0m\n\x1b]0;title\x07done\n",
            part1, part2
        );

        let sanitized = sanitize_output_for_history(&colored);
        assert_eq!(sanitized.redaction_count, 1);
        assert!(!sanitized.text.contains(&gh));
        assert!(!sanitized.text.contains("progress 10%"));
        assert!(!sanitized.text.contains("\x1b"));
        assert!(sanitized.text.contains("[REDACTED_GH_TOKEN]"));
        assert!(sanitized.text.ends_with("done\n"));
    }

    #[test]
    fn test_output_clamped_to_64kb_utf8_safe_after_masking() {
        let head_secret = mk_gh_classic();
        let tail_secret = format!("password={}", "TailSecretValue12345");
        let chunk = "あいうえお12345\n".repeat(4500); // > 90 KB UTF-8
        let raw = format!("{}\n{}\n{}", head_secret, chunk, tail_secret);

        let sanitized = sanitize_output_for_history(&raw);
        assert!(sanitized.truncated);
        assert!(sanitized.redaction_count >= 2);
        assert!(sanitized.text.len() <= HISTORY_OUTPUT_MAX_BYTES);
        assert!(!sanitized.text.contains(&head_secret));
        assert!(!sanitized.text.contains("TailSecretValue12345"));
        assert!(sanitized.text.contains("••••••••[REDACTED]"));
        // Verify valid UTF-8 and preserved non-secret tail
        assert!(std::str::from_utf8(sanitized.text.as_bytes()).is_ok());
    }

    #[test]
    fn test_command_sanitization_strips_controls_masks_and_clamps_to_16kb() {
        let tok = mk_gh_classic();
        let long_arg = "x".repeat(20_000);
        let raw = format!("echo\x07 {} {}", tok, long_arg);

        let sanitized = sanitize_command_for_history(&raw);
        assert!(sanitized.truncated);
        assert_eq!(sanitized.redaction_count, 1);
        assert!(sanitized.text.len() <= HISTORY_COMMAND_MAX_BYTES);
        assert!(!sanitized.text.contains('\x07'));
        assert!(!sanitized.text.contains(&tok));
        assert!(sanitized.text.contains("[REDACTED_GH_TOKEN]"));
    }

    #[test]
    fn test_binary_dump_omitted_while_japanese_utf8_preserved() {
        let binary = format!(
            "{}{}",
            "\x00\x01\x02\x03\x04\x05\x06\x08".repeat(12),
            "data"
        );
        let bin_res = sanitize_output_for_history(&binary);
        assert_eq!(bin_res.text, BINARY_OUTPUT_PLACEHOLDER);
        assert!(bin_res.truncated);

        let japanese = "ビルド成功：テスト全件パスしました 🚀\n".repeat(5);
        let jp_res = sanitize_output_for_history(&japanese);
        assert!(!jp_res.truncated);
        assert_eq!(jp_res.text, japanese);
    }

    #[derive(serde::Deserialize)]
    struct SharedMaskerVector {
        id: String,
        rule: String,
        input: String,
        expected_masked: String,
        expected_count: usize,
    }

    #[test]
    fn test_shared_secret_masker_vectors_parity() {
        let raw = include_str!("../../tests/fixtures/secret_masker_vectors.json");
        let vectors: Vec<SharedMaskerVector> =
            serde_json::from_str(raw).expect("parse secret_masker_vectors.json");
        assert!(vectors.len() >= 20, "expected full rule coverage vectors");

        for vec in &vectors {
            let res = mask_all(&vec.input);
            assert_eq!(
                res.masked_text, vec.expected_masked,
                "masked_text mismatch for vector {} (rule={})",
                vec.id, vec.rule
            );
            assert_eq!(
                res.redaction_count, vec.expected_count,
                "redaction_count mismatch for vector {} (rule={})",
                vec.id, vec.rule
            );
            assert_eq!(
                has_secrets(&vec.input),
                vec.expected_count > 0,
                "has_secrets mismatch for vector {} (rule={})",
                vec.id,
                vec.rule
            );
        }
    }
}
