//! The redactor every journal line passes through before it reaches the file.
//!
//! Three nets, each cheap: known secret VALUES (the registry [`set_secrets`]
//! fills when the sessionid is read or set), `TV_SESSIONID=` / `sessionid=`
//! assignments in free text, and fields whose NAME says secret (applied when
//! the line is built, see `line.rs`). The first net is the one that matters;
//! the other two catch a value the registry has not seen yet.

use std::borrow::Cow;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::RwLock;

pub const MASK: &str = "***";

/// Shorter values are not registered: masking every «abc» in the journal
/// would make it unreadable, and nothing that short is a credential here.
pub const MIN_SECRET_LEN: usize = 8;

static SECRETS: RwLock<Vec<String>> = RwLock::new(Vec::new());
/// Bumped on every change, so the writer re-reads the list only then.
static GEN: AtomicU64 = AtomicU64::new(0);

/// Register secret values (the TradingView sessionid, a login code): from now
/// on every journal line has them replaced by «***». Values are only ever
/// added; an old cookie stays masked after a new one is stored.
pub fn set_secrets(values: &[&str]) {
    let mut add: Vec<String> = Vec::new();
    for v in values {
        let v = v.trim();
        if v.chars().count() < MIN_SECRET_LEN {
            continue;
        }
        add.push(v.to_string());
        // The same value as it appears inside a JSON string (quotes, «\»).
        if let Ok(esc) = serde_json::to_string(v) {
            let esc = esc[1..esc.len() - 1].to_string();
            if esc != v {
                add.push(esc);
            }
        }
    }
    if add.is_empty() {
        return;
    }
    let mut s = SECRETS.write().unwrap_or_else(|e| e.into_inner());
    let before = s.len();
    for a in add {
        if !s.contains(&a) {
            s.push(a);
        }
    }
    // Longest first: a secret that contains another is masked whole.
    s.sort_by_key(|x| std::cmp::Reverse(x.len()));
    if s.len() != before {
        GEN.fetch_add(1, Ordering::Release);
    }
}

/// The registry's generation (changes when [`set_secrets`] added something).
pub fn generation() -> u64 {
    GEN.load(Ordering::Acquire)
}

/// A copy of the registry, for the writer's cache.
pub fn secrets() -> Vec<String> {
    SECRETS.read().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Assignments whose value is masked wherever they appear in free text
/// (an error message quoting an environment, a process's stderr).
const ASSIGNMENTS: [&str; 2] = ["tv_sessionid=", "sessionid="];

/// Mask `secrets` and every [`ASSIGNMENTS`] value in `line`.
pub fn redact<'a>(line: &'a str, secrets: &[String]) -> Cow<'a, str> {
    let mut out = Cow::Borrowed(line);
    for s in secrets {
        if !s.is_empty() && out.contains(s.as_str()) {
            out = Cow::Owned(out.replace(s.as_str(), MASK));
        }
    }
    if let Some(masked) = mask_assignments(&out) {
        out = Cow::Owned(masked);
    }
    out
}

/// `sessionid=<v>` → `sessionid=***` (ASCII case-insensitive), `None` when
/// there is nothing to mask.
fn mask_assignments(s: &str) -> Option<String> {
    let lower = s.to_ascii_lowercase();
    if !ASSIGNMENTS.iter().any(|a| lower.contains(a)) {
        return None;
    }
    let b = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    let mut changed = false;
    while i < b.len() {
        let hit = ASSIGNMENTS
            .iter()
            .find(|a| lower.as_bytes()[i..].starts_with(a.as_bytes()));
        match hit {
            Some(a) => {
                let start = i + a.len();
                let mut end = start;
                while end < b.len() && !is_value_end(b[end]) {
                    end += 1;
                }
                out.push_str(&s[i..start]);
                if end > start && &s[start..end] != MASK {
                    out.push_str(MASK);
                    changed = true;
                } else {
                    out.push_str(&s[start..end]);
                }
                i = end;
            }
            None => {
                // `i` is always on a char boundary: matches are ASCII and the
                // value scan stops on ASCII bytes only.
                let ch = s[i..].chars().next().map_or(1, char::len_utf8);
                out.push_str(&s[i..i + ch]);
                i += ch;
            }
        }
    }
    changed.then_some(out)
}

/// Where a cookie value ends in free text or inside a JSON string.
fn is_value_end(c: u8) -> bool {
    matches!(
        c,
        b' ' | b'\t'
            | b'\r'
            | b'\n'
            | b'"'
            | b'\''
            | b';'
            | b'&'
            | b','
            | b'\\'
            | b')'
            | b']'
            | b'}'
    )
}

/// A field whose name says it holds a secret: its value is never written.
/// `session_id` (the Claude conversation) and `input_tokens` are not secrets;
/// a `has_*` flag is a bool and never masked.
pub fn sensitive_field(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    if n.starts_with("has_") || n.ends_with("tokens") {
        return false;
    }
    matches!(
        n.as_str(),
        "token"
            | "secret"
            | "password"
            | "cookie"
            | "sessionid"
            | "tv_session"
            | "tv_sessionid"
            | "api_key"
            | "apikey"
            | "login_code"
    ) || n.ends_with("_token")
        || n.ends_with("_secret")
        || n.ends_with("_password")
        || n.ends_with("_cookie")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_values_are_masked_everywhere_in_a_line() {
        let s = vec!["deadbeefcafe0123".to_string()];
        let l =
            r#"{"msg":"x","detail":"cookie deadbeefcafe0123 refused","env":"A=deadbeefcafe0123"}"#;
        let r = redact(l, &s);
        assert!(!r.contains("deadbeefcafe0123"), "{r}");
        assert_eq!(r.matches(MASK).count(), 2);
        assert!(matches!(redact("nothing here", &s), Cow::Borrowed(_)));
    }

    #[test]
    fn assignments_are_masked_case_insensitively_and_only_their_value() {
        let r = redact(
            "spawn TV_SESSIONID=abc123xyz PATH=/bin; Cookie: sessionid=q1w2e3;path=/",
            &[],
        );
        assert_eq!(
            r,
            "spawn TV_SESSIONID=*** PATH=/bin; Cookie: sessionid=***;path=/"
        );
        // Inside a JSON string the value ends at the escaped quote.
        let r = redact(r#"{"d":"env \"TV_SESSIONID=zzz\" set"}"#, &[]);
        assert_eq!(r, r#"{"d":"env \"TV_SESSIONID=***\" set"}"#);
        // Already masked, empty, or unicode around: left alone.
        assert!(matches!(redact("sessionid=*** ok", &[]), Cow::Borrowed(_)));
        assert!(matches!(redact("sessionid= ok", &[]), Cow::Borrowed(_)));
        assert_eq!(redact("Кука sessionid=ёж!", &[]), "Кука sessionid=***");
    }

    #[test]
    fn the_registry_keeps_long_values_and_their_json_form() {
        set_secrets(&["short", "  registry\"value\\0042  "]);
        let s = secrets();
        assert!(!s.iter().any(|x| x == "short"));
        assert!(s.iter().any(|x| x == "registry\"value\\0042"));
        assert!(s.iter().any(|x| x == r#"registry\"value\\0042"#));
        let g = generation();
        set_secrets(&["registry\"value\\0042"]);
        assert_eq!(generation(), g, "nothing new, no new generation");
        let line = serde_json::json!({ "detail": "got registry\"value\\0042" }).to_string();
        assert!(!redact(&line, &secrets()).contains("registry"), "{line}");
    }

    #[test]
    fn field_names_that_say_secret() {
        for n in [
            "token",
            "oauth_token",
            "TV_SESSIONID",
            "cookie",
            "password",
            "login_code",
        ] {
            assert!(sensitive_field(n), "{n}");
        }
        for n in [
            "session_id",
            "input_tokens",
            "output_tokens",
            "has_tv_session",
            "key",
            "code",
        ] {
            assert!(!sensitive_field(n), "{n}");
        }
    }
}
