//! Secret detector ported from no-leaky's detect.py. Values are matched in memory only;
//! callers get kinds, byte spans and fingerprints, never the value itself.

use std::fmt;
use std::sync::OnceLock;

use regex::Regex;
use sha2::{Digest, Sha256};

use super::known::Known;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tier {
    Certain,
    Likely,
    Public,
}

impl Tier {
    pub(crate) fn rank(self) -> u8 {
        self as u8
    }
}

/// A finding. `start..end` is the byte range of the value inside the scanned text.
#[derive(Clone, PartialEq, Eq)]
pub struct Hit {
    pub kind: &'static str,
    pub tier: Tier,
    pub start: usize,
    pub end: usize,
    pub fp: String,
}

// Manual Debug so a stray `{:?}` can never print more than kind, tier and fingerprint.
impl fmt::Debug for Hit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Hit({}, {:?}, fp {})", self.kind, self.tier, self.fp)
    }
}

pub fn fingerprint(value: &str) -> String {
    let digest = Sha256::digest(value.as_bytes());
    digest.iter().take(4).map(|b| format!("{b:02x}")).collect()
}

struct Vendor {
    kind: &'static str,
    tier: Tier,
    rx: Regex,
    group: usize,
}

struct Rules {
    vendor: Vec<Vendor>,
    quick: Regex,
    assign: Regex,
    sensitive_word: Regex,
    name_before: Regex,
    public_name: Regex,
    model_name: Regex,
    email_value: Regex,
    placeholder: Regex,
    fixture: Regex,
    dotted: Regex,
    words: Regex,
    slug: Regex,
    token: Regex,
    presigned_param: Regex,
    url_end: Regex,
    url_password_only: Regex,
}

fn re(p: &str) -> Regex {
    Regex::new(p).expect("static pattern")
}

fn rules() -> &'static Rules {
    static RULES: OnceLock<Rules> = OnceLock::new();
    RULES.get_or_init(|| {
        // Order breaks ties at equal span.
        let table: [(&str, Tier, &str, usize); 13] = [
            ("anthropic", Tier::Certain, r"\bsk-ant-[A-Za-z0-9_\-]{20,}", 0),
            ("openai", Tier::Certain, r"\bsk-(?:proj-|svcacct-)?[A-Za-z0-9_\-]{20,}", 0),
            ("aws", Tier::Certain, r"\b(?:AKIA|ASIA)[0-9A-Z]{16}\b", 0),
            (
                "github",
                Tier::Certain,
                r"\bgh[pousr]_[A-Za-z0-9]{36,}\b|\bgithub_pat_[A-Za-z0-9_]{60,}\b",
                0,
            ),
            ("google", Tier::Certain, r"\bAIza[0-9A-Za-z_\-]{35}", 0),
            ("slack", Tier::Certain, r"\bxox[abposr]-[A-Za-z0-9-]{10,}", 0),
            ("npm", Tier::Certain, r"\bnpm_[A-Za-z0-9]{36}\b", 0),
            ("stripe", Tier::Certain, r"\b(?:sk|rk)_(?:live|test)_[A-Za-z0-9]{16,}", 0),
            ("stripe_publishable", Tier::Public, r"\bpk_(?:live|test)_[A-Za-z0-9]{16,}", 0),
            (
                "private_key",
                Tier::Certain,
                r"(?s)-----BEGIN [A-Z ]*PRIVATE KEY-----(?:(?:\\+[rn]|\s)+[A-Za-z0-9+/=]{16,})+(?:(?:(?:\\+[rn]|\s)+[A-Za-z0-9+/=]{1,15})?(?:\\+[rn]|\s)*-----END [A-Z ]*PRIVATE KEY-----)?",
                0,
            ),
            (
                "jwt",
                Tier::Likely,
                r"\beyJ[A-Za-z0-9_-]{8,}\.eyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}",
                0,
            ),
            (
                "url_password",
                Tier::Likely,
                r#"\b[a-z][a-z0-9+.-]*://[^\s:/@"']+:([^\s@/"']{8,})@"#,
                1,
            ),
            ("bearer", Tier::Likely, r"(?i)\bbearer\s+([A-Za-z0-9._~+/-]{16,}=*)", 1),
        ];
        Rules {
            vendor: table
                .iter()
                .map(|&(kind, tier, p, group)| Vendor { kind, tier, rx: re(p), group })
                .collect(),
            quick: re(
                r"AKIA|ASIA|gh[pousr]_|github_pat_|sk-|AIza|xox|npm_|[srp]k_|-----BEGIN|eyJ|://|[Bb][Ee][Aa][Rr][Ee][Rr]",
            ),
            // The Python lookbehind (after an escaped \n, or not after a word char) becomes a consumed prefix.
            assign: re(
                r#"(?:^|\\[nrt]|[^A-Za-z0-9_\\])(?P<name>[A-Za-z0-9_]*(?i:key|token|secret|passwd|password)[A-Za-z0-9_]*)(?:\\?["'])?[ \t]*[:=][ \t]*(?:\\?["'])?(?P<val>[A-Za-z0-9_\-./+=:@!#$%^&*]{16,})"#,
            ),
            sensitive_word: re(r"(?i)key|token|secret|passw"),
            name_before: re(
                r#"([A-Za-z_][A-Za-z0-9_]*)(?:\\?["'])?[ \t]*[:=][ \t]*(?:\\?["'])?$"#,
            ),
            public_name: re(
                r"(?i)^(?:PUBLIC_|NEXT_PUBLIC_|VITE_|EXPO_PUBLIC_)|(?:^|_)(?:PUBLISHABLE|ANON|VAPID_PUBLIC|CLIENT_?ID)(?:_|$)",
            ),
            model_name: re(r"(?i)(?:^|_)MODEL(?:_|$)"),
            email_value: re(r"^[\w.%+-]+@[\w-]+(?:\.[\w-]+)+$"),
            // x{6,}: a real key can contain xxxx by chance.
            placeholder: re(r"(?i)changeme|example|placeholder|dummy|your_|your-|x{6,}|<|>|\$\{"),
            fixture: re(
                r"(?i)^(?:tests?|testdata|spec|fixtures?|examples?|samples?|mocks?|__mocks__|__fixtures__)$|\.(?:example|sample|template|dist)(?:\.[\w-]+)?$",
            ),
            dotted: re(r"^[A-Za-z_]\w*(?:\.[A-Za-z_]\w*)+$"),
            words: re(r"^[A-Za-z_]+$"),
            slug: re(r"^(?:[a-z]+\d*|\d+)(?:[-_:.](?:[a-z]+\d*|\d+)){2,}$"),
            token: re(r"[A-Za-z0-9_\-./+=:@!#$%^&*~]{16,}"),
            presigned_param: re(r"(?i)[?&]X-Amz-(?:Credential|Security-Token)=$"),
            url_password_only: re(r"://[^/@\s]+:[^/@\s]+@"),
            url_end: re(r#"[\s"'<>\\]"#),
        }
    })
}

// A vendor key under a public-looking name is still a leak, so only these kinds can turn public by name.
const PUBLIC_BY_NAME: [&str; 4] = ["google", "jwt", "assignment", "known"];

// Words next to key/token/secret that make the name describe something else (tokenUrl, cache_key).
const AFTER_WORD: &[&str] = &[
    "url", "uri", "urls", "name", "names", "id", "ids", "path", "file", "source", "src", "ref",
    "type", "estimate", "count", "limit", "len", "length", "prefix", "header", "field", "env",
    "var", "policy", "endpoint", "ttl", "expiry", "expires", "timeout", "arn", "version", "kind",
    "label", "mode", "format", "store", "dir", "location", "provider", "manager", "required",
    "enabled", "error", "errors", "tests", "test", "redacted", "hash", "line",
];
const BEFORE_WORD: &[&str] = &[
    "cache",
    "sort",
    "primary",
    "foreign",
    "partition",
    "idempotency",
    "object",
    "row",
    "map",
    "lookup",
    "public",
    "max",
    "min",
    "next",
    "page",
    "gateway",
    "dedupe",
    "dedup",
    "unique",
    "composite",
    "hash",
    "range",
    "shard",
    "cursor",
    "index",
    "storage",
    "translation",
    "query",
    "group",
    "routing",
    "network",
    "i18n",
    "existing",
    "topology",
    "spawn",
    "file",
    "media",
    "entity",
];
// A name that starts like a boolean flag (hasSavedKey, is_token_valid) holds a flag, not the secret.
const FLAG_FIRST: &[&str] = &[
    "has", "have", "needs", "need", "is", "should", "use", "uses", "can", "show", "require",
    "requires",
];

pub fn is_placeholder(value: &str) -> bool {
    let mut chars = value.chars();
    let one_char = chars.next().is_some_and(|first| chars.all(|c| c == first));
    rules().placeholder.is_match(value) || value == "user:pass" || one_char
}

pub fn is_fixture_path(path: &str) -> bool {
    path.split(['/', '\\'])
        .any(|part| rules().fixture.is_match(part))
}

/// The word split of `[A-Z]?[a-z]+|[A-Z]+(?![a-z])|\d+`, done by hand because the pattern needs a lookahead.
fn name_words(name: &str) -> Vec<String> {
    let b = name.as_bytes();
    let run = |from: usize, f: fn(&u8) -> bool| b[from..].iter().take_while(|c| f(c)).count();
    let mut words = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let end = if b[i].is_ascii_digit() {
            i + run(i, u8::is_ascii_digit)
        } else if b[i].is_ascii_lowercase() {
            i + run(i, u8::is_ascii_lowercase)
        } else if b[i].is_ascii_uppercase() {
            let caps = run(i, u8::is_ascii_uppercase);
            let after = i + caps;
            if caps == 1 && b.get(after).is_some_and(u8::is_ascii_lowercase) {
                after + run(after, u8::is_ascii_lowercase)
            } else if b.get(after).is_some_and(u8::is_ascii_lowercase) {
                after - 1 // the last capital starts the next word (HTTPServer)
            } else {
                after
            }
        } else {
            i += 1;
            continue;
        };
        words.push(name.get(i..end).unwrap_or_default().to_ascii_lowercase());
        i = end;
    }
    words
}

fn weak_name(name: &str) -> bool {
    let words = name_words(name);
    let is_sensitive = |w: &String| {
        matches!(
            w.as_str(),
            "key" | "token" | "secret" | "passwd" | "password"
        )
    };
    let Some(i) = words.iter().rposition(is_sensitive) else {
        return true;
    };
    if words.len() == 1 && words[0] == "key" {
        return true;
    }
    FLAG_FIRST.contains(&words[0].as_str())
        || words
            .get(i + 1)
            .is_some_and(|w| AFTER_WORD.contains(&w.as_str()))
        || (i > 0 && BEFORE_WORD.contains(&words[i - 1].as_str()))
}

/// Whether a `.env` style value is too plain to learn as a secret, as in detect.py `_source_values`.
pub(super) fn is_plain_value(name: &str, val: &str) -> bool {
    let r = rules();
    is_placeholder(val)
        || r.public_name.is_match(name)
        || val.starts_with(['/', '~', '$'])
        || (r.model_name.is_match(name) && weak_name(name))
        || val.bytes().all(|b| b.is_ascii_digit())
        || r.dotted.is_match(val)
        || r.words.is_match(val)
        || r.email_value.is_match(val)
        || (val.contains("://") && !r.url_password_only.is_match(val))
}

fn code_like(text: &str, val: &str, end: usize) -> bool {
    let r = rules();
    let next = text.get(end..).and_then(|t| t.chars().next());
    matches!(next, Some('(' | '['))
        || val.starts_with(['/', '~', '$', '='])
        || val.starts_with("./")
        || val.bytes().all(|c| c.is_ascii_digit())
        || val.contains("://")
        || r.dotted.is_match(val)
        || r.words.is_match(val)
        || r.slug.is_match(val)
}

/// ASSIGN matches as (name, val_start, val_end), run only on lines that hold a sensitive word.
fn assignments(text: &str) -> Vec<(&str, usize, usize)> {
    let r = rules();
    let mut out = Vec::new();
    let mut done = 0;
    for hit in r.sensitive_word.find_iter(text) {
        if hit.start() < done {
            continue;
        }
        let lo = text.as_bytes()[..hit.start()]
            .iter()
            .rposition(|&c| c == b'\n')
            .map_or(0, |p| p + 1);
        let hi = text.as_bytes()[hit.end()..]
            .iter()
            .position(|&c| c == b'\n')
            .map_or(text.len(), |p| hit.end() + p);
        done = hi;
        let Some(line) = text.get(lo..hi) else {
            continue;
        };
        for m in r.assign.captures_iter(line) {
            let (name, val) = (m.name("name"), m.name("val"));
            if let (Some(name), Some(val)) = (name, val) {
                out.push((name.as_str(), lo + val.start(), lo + val.end()));
            }
        }
    }
    out
}

/// Move `i` to the nearest char boundary at or after it.
fn ceil_boundary(text: &str, mut i: usize) -> usize {
    while i < text.len() && !text.is_char_boundary(i) {
        i += 1;
    }
    i.min(text.len())
}

fn name_before(text: &str, start: usize) -> Option<&str> {
    let lo = ceil_boundary(text, start.saturating_sub(100));
    let window = text.get(lo..start)?;
    rules()
        .name_before
        .captures(window)
        .and_then(|m| m.get(1))
        .map(|m| m.as_str())
}

/// A SigV4 presigned URL is a short-lived capability; its key id and session token cannot sign anything new.
fn in_presigned(text: &str, s: usize, e: usize) -> bool {
    let r = rules();
    let before = ceil_boundary(text, s.saturating_sub(30));
    if !text
        .get(before..s)
        .is_some_and(|t| r.presigned_param.is_match(t))
    {
        return false;
    }
    let end = r.url_end.find_at(text, e).map_or(text.len(), |m| m.start());
    let floor = ceil_boundary(text, s.saturating_sub(4096));
    let start = text
        .get(floor..s)
        .and_then(|w| r.url_end.find_iter(w).last().map(|m| floor + m.end()))
        .unwrap_or(floor);
    text.get(start..end)
        .is_some_and(|u| u.to_ascii_lowercase().contains("x-amz-signature="))
}

/// (offset, text) pieces of a token that could be a whole known value.
fn candidates(token: &str) -> Vec<(usize, &str)> {
    let mut pieces = vec![(0, token)];
    let mut off = 0;
    for part in token.split(['@', '/']) {
        if !part.is_empty() {
            pieces.push((off, part));
        }
        off += part.len() + 1;
    }
    let mut out = Vec::new();
    for (off, piece) in pieces {
        out.push((off, piece));
        for (i, c) in piece.char_indices() {
            if let (true, Some(rest)) = (c == '=' || c == ':', piece.get(i + 1..)) {
                out.push((off + i + 1, rest));
            }
        }
    }
    out
}

struct Cand {
    start: usize,
    end: usize,
    kind: &'static str,
    tier: Tier,
    name: Option<String>,
    order: usize,
}

pub fn find(text: &str, known: &Known) -> Vec<Hit> {
    let r = rules();
    let mut cands: Vec<Cand> = Vec::new();
    if !known.is_empty() {
        for m in r.token.find_iter(text) {
            for (off, piece) in candidates(m.as_str()) {
                if let (true, Some(name)) = (piece.len() >= 16, known.contains(piece)) {
                    let s = m.start() + off;
                    cands.push(Cand {
                        start: s,
                        end: s + piece.len(),
                        kind: "known",
                        tier: Tier::Certain,
                        name: Some(name.to_string()),
                        order: r.vendor.len() + 1,
                    });
                }
            }
        }
    }
    if r.quick.is_match(text) {
        for (order, v) in r.vendor.iter().enumerate() {
            for caps in v.rx.captures_iter(text) {
                let Some(m) = caps.get(v.group) else { continue };
                if !is_placeholder(m.as_str()) {
                    cands.push(Cand {
                        start: m.start(),
                        end: m.end(),
                        kind: v.kind,
                        tier: v.tier,
                        name: None,
                        order,
                    });
                }
            }
        }
    }
    for (name, s, e) in assignments(text) {
        let val = text.get(s..e).unwrap_or("");
        if code_like(text, val, e) || is_placeholder(val) || weak_name(name) {
            continue;
        }
        cands.push(Cand {
            start: s,
            end: e,
            kind: "assignment",
            tier: Tier::Likely,
            name: Some(name.to_string()),
            order: r.vendor.len(),
        });
    }
    // Longest span wins, then the stronger tier, then table order.
    cands.sort_by_key(|c| (std::cmp::Reverse(c.end - c.start), c.tier.rank(), c.order));
    let mut taken: Vec<Cand> = Vec::new();
    for c in cands {
        if taken.iter().all(|t| c.end <= t.start || c.start >= t.end) {
            taken.push(c);
        }
    }
    taken.sort_by_key(|c| (c.start, c.end));
    let mut out = Vec::new();
    for c in taken {
        if in_presigned(text, c.start, c.end) {
            continue;
        }
        let mut tier = c.tier;
        let name = c.name.as_deref().or_else(|| name_before(text, c.start));
        if PUBLIC_BY_NAME.contains(&c.kind) && name.is_some_and(|n| r.public_name.is_match(n)) {
            tier = Tier::Public;
        }
        let fp = fingerprint(text.get(c.start..c.end).unwrap_or(""));
        out.push(Hit {
            kind: c.kind,
            tier,
            start: c.start,
            end: c.end,
            fp,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALNUM: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    const UPPER: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";

    // Fake values are built at runtime so no key literal sits in the source; the seed is shared, so tests never rely on exact values.
    fn rand_from(alphabet: &[u8], n: usize) -> String {
        use std::sync::atomic::{AtomicU64, Ordering};
        static SEED: AtomicU64 = AtomicU64::new(0x9E37_79B9_7F4A_7C15);
        let mut out: Vec<u8> = (0..n)
            .map(|_| {
                let x = SEED.fetch_add(0x2545_F491_4F6C_DD1D, Ordering::Relaxed);
                alphabet[(x.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 33) as usize % alphabet.len()]
            })
            .collect();
        // Always mix letters and digits so a value is never word-only or digit-only.
        out[0] = if alphabet == UPPER { b'K' } else { b'k' };
        out[n - 1] = b'7';
        String::from_utf8(out).unwrap()
    }

    fn rand(n: usize) -> String {
        rand_from(ALNUM, n)
    }

    fn fake(kind: &str) -> String {
        match kind {
            "aws" => format!("AKIA{}", rand_from(UPPER, 16)),
            "github" => format!("ghp_{}", rand(36)),
            "anthropic" => format!("sk-ant-api03-{}", rand(40)),
            "openai" => format!("sk-proj-{}", rand(40)),
            "google" => format!("AIza{}", rand(35)),
            "slack" => format!("xoxb-{}-{}", rand_from(b"0123456789", 12), rand(24)),
            "npm" => format!("npm_{}", rand(36)),
            "stripe" => format!("sk_live_{}", rand(24)),
            "stripe_publishable" => format!("pk_live_{}", rand(24)),
            "jwt" => format!("eyJ{}.eyJ{}.{}", rand(20), rand(30), rand(40)),
            "private_key" => format!(
                "-----BEGIN OPENSSH PRIVATE KEY-----\n{}\n{}\n{}\n-----END OPENSSH PRIVATE KEY-----",
                rand(64),
                rand(64),
                rand(64)
            ),
            "url_password" => rand(20),
            "bearer" => rand(32),
            _ => unreachable!(),
        }
    }

    fn scan(text: &str) -> Vec<Hit> {
        find(text, &Known::empty())
    }

    #[test]
    fn finds_each_vendor_kind() {
        let want = [
            ("anthropic", Tier::Certain),
            ("openai", Tier::Certain),
            ("aws", Tier::Certain),
            ("github", Tier::Certain),
            ("google", Tier::Certain),
            ("slack", Tier::Certain),
            ("npm", Tier::Certain),
            ("stripe", Tier::Certain),
            ("stripe_publishable", Tier::Public),
            ("private_key", Tier::Certain),
            ("jwt", Tier::Likely),
            ("url_password", Tier::Likely),
            ("bearer", Tier::Likely),
        ];
        for (kind, tier) in want {
            let v = fake(kind);
            let text = match kind {
                "url_password" => format!("DATABASE_URL=postgres://user:{v}@db.internal:5432/app"),
                "bearer" => format!("Authorization: Bearer {v}"),
                "private_key" => format!(
                    "{{\"stdout\":\"before\\n{}\\nafter\"}}",
                    v.replace('\n', "\\n")
                ),
                _ => format!("note {v} end"),
            };
            let hits = scan(&text);
            assert_eq!(hits.len(), 1, "{kind}");
            assert_eq!((hits[0].kind, hits[0].tier), (kind, tier), "{kind}");
            if kind != "private_key" {
                assert_eq!(
                    text.get(hits[0].start..hits[0].end),
                    Some(v.as_str()),
                    "{kind} span"
                );
                assert_eq!(hits[0].fp, fingerprint(&v), "{kind} fp");
            }
        }
    }

    #[test]
    fn vendor_key_found_in_each_wrapper() {
        for kind in [
            "aws",
            "github",
            "anthropic",
            "openai",
            "google",
            "slack",
            "npm",
            "stripe",
        ] {
            let v = fake(kind);
            for text in [
                format!("KEY={v}"),
                format!("KEY = \"{v}\""),
                format!("+  \"key\": \"{v}\","),
                format!("Authorization: Bearer {v}"),
                format!("{{\"content\":\"API_KEY=\\\"{v}\\\"\"}}"),
            ] {
                let hits = scan(&text);
                assert_eq!(hits.len(), 1, "{kind} in {text}");
                assert_eq!((hits[0].kind, hits[0].tier), (kind, Tier::Certain));
                assert_eq!(text.get(hits[0].start..hits[0].end), Some(v.as_str()));
            }
        }
    }

    #[test]
    fn fingerprint_matches_no_leaky() {
        assert_eq!(fingerprint("abc"), "ba7816bf");
    }

    #[test]
    fn skips_placeholders() {
        for text in [
            "sk-xxxxxxxxxxxxxxxxxxxx",
            "YOUR_API_KEY",
            "<token>",
            "changeme",
            "API_KEY=changeme",
            "API_KEY=${API_KEY}",
            "API_KEY=your_api_key_goes_here",
        ] {
            assert!(scan(text).is_empty(), "{text}");
        }
        assert!(is_placeholder(&"a".repeat(30)));
        assert!(!is_placeholder(&rand(24)));
        let stripe = fake("stripe");
        let inner = format!(
            "{}XxXx{}",
            stripe.get(..12).unwrap(),
            stripe.get(16..).unwrap()
        );
        assert_eq!(scan(&inner)[0].kind, "stripe");
    }

    #[test]
    fn skips_presigned_urls() {
        let kid = fake("aws");
        let sts = rand(300);
        let q = format!(
            "X-Amz-Algorithm=AWS4-HMAC-SHA256&X-Amz-Credential={kid}%2F20261116%2Fus-east-1%2Fs3%2Faws4_request&X-Amz-Date=20261116T103653Z&X-Amz-Security-Token={sts}&X-Amz-SignedHeaders=host"
        );
        let signed = format!(
            "https://b.s3.example.net/u/a.mp3?{q}&X-Amz-Signature={}",
            "ab12".repeat(16)
        );
        assert!(scan(&signed).is_empty());
        assert!(scan(&format!("{{\"uploadUrl\":\"{signed}\"}}")).is_empty());
        let other = fake("aws");
        let kinds: Vec<_> = scan(&format!("{signed} and {other}"))
            .iter()
            .map(|h| h.kind)
            .collect();
        assert_eq!(kinds, ["aws"]);
        let unsigned = format!("https://b.s3.example.net/a?{q}");
        assert!(scan(&unsigned).iter().any(|h| h.kind == "aws"));
    }

    #[test]
    fn skips_fixture_paths() {
        for p in [
            "/repo/tests/fixtures/keys.txt",
            "/repo/.env.example",
            "/repo/test/keys.txt",
            "/repo/spec/fixtures/a.json",
            "/repo/__mocks__/x.js",
            "/r/examples/.env",
            "/r/app/.env.sample",
            "/r/app/config.template.yml",
        ] {
            assert!(is_fixture_path(p), "{p}");
        }
        for p in [
            "/repo/app/.env",
            "/project/latest-api/.env",
            "/x/contest/.env",
            "/x/attestation/a.yml",
            "/x/hammock/.env",
        ] {
            assert!(!is_fixture_path(p), "{p}");
        }
    }

    #[test]
    fn assignment_with_weak_name_is_not_a_secret() {
        assert!(scan("has_token = true").is_empty());
        assert!(scan(&format!("hasSavedKey = \"{}\"", rand(24))).is_empty());
        assert!(scan(&format!("key = \"{}\"", rand(24))).is_empty());
        assert!(scan(&format!("tokenRequired: \"{}\"", rand(20))).is_empty());
        let pw = rand(20);
        let hits = scan(&format!("DB_PASSWORD={pw}"));
        assert_eq!(hits.len(), 1);
        assert_eq!((hits[0].kind, hits[0].tier), ("assignment", Tier::Likely));
    }

    #[test]
    fn assignment_after_an_escaped_newline() {
        let text = format!("{{\"stdout\":\"line one\\nDB_PASSWORD={}\\n\"}}", rand(24));
        let hits = scan(&text);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].kind, "assignment");
    }

    #[test]
    fn code_on_the_right_is_not_a_secret() {
        let pass = |text: &str| assert!(scan(text).is_empty(), "{text}");
        for text in [
            "SECRET_NAME = re.compile(",
            "API_TOKEN = re.compile(r\"x\")",
            "TOKEN_PATTERNS = [",
            "token = token.strip()",
            "TOKEN_LIMIT = 100000",
            "api_key = os.environ[\"API_KEY\"]",
            "PASSWORD_FILE=/etc/app/pw",
            "API_TOKEN=./config/secrets/app.txt",
            "openai==2.9.0",
            "DATABASE_URL=postgres://localhost:5432/app",
            concat!("DATABASE_URL=postgres://user:", "pa", "ss", "@localhost/db"),
            "KEY = \"\"",
            "key={item}",
            "SECRET_KEY_PATTERN = some_module.build_pattern_for_keys(x)",
            "AUTH_TOKEN = self.config.auth_token_value",
            "firstToken === 'abcdefghijklmnopqrstuv'",
            "api_key: str = field(default_factory=load_api_key)",
            "API_KEY=changeme",
            "API_KEY=user:pass",
            "API_KEY=xxxxxxxxxxxxxxxxxxxx",
            "API_KEY=<your-token-here-please>",
            "API_KEY=${API_KEY}",
            "API_KEY=your_api_key_goes_here",
            "export TOKEN=$(cat ~/.token-file-somewhere)",
            "local_network_gateway_key = \"lng-office-prod-gateway01\"",
            "apiKeyUrl = \"https://api.example.com/v1/keys/rotate\"",
            "ig_cache_key = \"ig:feed:user:12345:page:2\"",
            "secret_source = \"vault-kv-prod-apps-main-01\"",
            "tokenUrl: \"https://auth.example.com/oauth/token2\"",
            "secretName: \"app-db-credentials-prod-2\"",
            "token_estimate = 1234567890123456",
            "partitionKey: \"tenant-0001-orders-2026-11\"",
            "idempotency_key = \"order-2026-11-10-000123\"",
            concat!(
                "SECRET_ARN=arn:aws:secretsmanager:reg1:",
                "000000",
                "000000",
                ":secret:app-db-AbC123"
            ),
            "The header looks like -----BEGIN OPENSSH PRIVATE KEY----- and then the body follows",
            "AR_ENCRYPTION_KEY=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaab",
        ] {
            pass(text);
        }
        // Names that read as a flag, an id or a lookup key, with a random-looking value.
        for template in [
            "key = \"{}\"",
            "\"Key\": \"{}\"",
            "topologyKey: \"kubernetes.io/{}\"",
            "hasSavedOpenaiKey = \"{}\"",
            "tokenRequired: \"{}\"",
            "existingSecret: \"{}\"",
            "local_auth_token_hash = \"{}\"",
            "project_key_tests = \"{}\"",
            "\"media_key\":\"{}\"",
            "\"entityKey\":\"{}\"",
        ] {
            let len = if template.contains("hash") || template.contains("tests") {
                40
            } else {
                24
            };
            pass(&template.replacen(
                "{}",
                &rand(if template.contains("kubernetes") {
                    12
                } else {
                    len
                }),
                1,
            ));
        }
    }

    #[test]
    fn sensitive_names_with_a_random_value_stay_likely() {
        for template in [
            "refresh_token = \"{}\"",
            "STRIPE_SECRET_KEY={}",
            "apiKey: '{}'",
            "client_secret={}",
            "accessToken = \"{}\"",
            "DB_PASSWORD={}",
            "token: {}",
        ] {
            let hits = scan(&template.replacen("{}", &rand(32), 1));
            assert_eq!(hits.len(), 1, "{template}");
            assert_eq!(
                (hits[0].kind, hits[0].tier),
                ("assignment", Tier::Likely),
                "{template}"
            );
        }
    }

    #[test]
    fn same_value_twice_gives_two_hits_with_one_fingerprint() {
        for kind in [
            "aws",
            "github",
            "anthropic",
            "openai",
            "google",
            "slack",
            "npm",
            "stripe",
        ] {
            let v = fake(kind);
            let hits = scan(&format!("a {v} b {v}"));
            assert_eq!(hits.len(), 2, "{kind}");
            assert_eq!(hits[0].fp, hits[1].fp, "{kind}");
        }
    }

    #[test]
    fn jwt_inside_a_url_password_is_one_finding() {
        let hits = scan(&format!("postgres://user:{}@host/db", fake("jwt")));
        assert_eq!(hits.len(), 1);
    }

    #[test]
    fn public_names_demote_only_weak_kinds() {
        assert_eq!(
            scan(&format!("NEXT_PUBLIC_API_KEY={}", rand(24)))[0].tier,
            Tier::Public
        );
        assert_eq!(
            scan(&format!("NEXT_PUBLIC_MAPS_KEY={}", fake("google")))[0].tier,
            Tier::Public
        );
        assert_eq!(
            scan(&format!("SUPABASE_ANON_KEY={}", fake("jwt")))[0].tier,
            Tier::Public
        );
        assert_eq!(
            scan(&format!("VITE_KEY={}", fake("stripe")))[0].tier,
            Tier::Certain
        );
        assert_eq!(
            scan(&format!("CANONICAL_KEY={}", rand(24)))[0].tier,
            Tier::Likely
        );
    }

    #[test]
    fn name_words_split_like_the_original() {
        assert_eq!(name_words("HTTPServerKey"), ["http", "server", "key"]);
        assert_eq!(name_words("DB_PASSWORD2"), ["db", "password", "2"]);
        assert_eq!(name_words("apiKeyUrl"), ["api", "key", "url"]);
    }

    #[test]
    fn hit_never_contains_the_value_in_debug() {
        let v = fake("github");
        let hits = scan(&format!("x {v} y"));
        let shown = format!("{:?}", hits[0]);
        assert!(!shown.contains(&v) && !shown.contains(v.get(4..12).unwrap()));
        assert!(shown.contains("github") && shown.contains(&hits[0].fp));
    }
}
