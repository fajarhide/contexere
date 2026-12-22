use crate::distillers::Distiller;
use crate::guard::limits::{
    MAX_ENDPOINT_SEGMENT, MAX_FILE_EXTENSION, MAX_LABEL_LEN, MAX_PARENTHESES_DEPTH,
    MAX_SOURCE_FILE_NAME, MIN_LABEL_SECRET_RUN, MIN_PLACEHOLDER_RUN, MIN_PROSE_WORDS,
    MIN_SECRET_RUN,
};
use crate::pipeline::{OutputSegment, SignalTier};

pub struct SystemOpsDistiller;

impl Distiller for SystemOpsDistiller {
    fn distill(
        &self,
        segments: &[OutputSegment],
        input: &str,
        _session: Option<&crate::pipeline::SessionState>,
    ) -> Option<String> {
        let lines: Vec<&str> = input.lines().collect();
        if lines.is_empty() {
            return None;
        }

        Some(if is_env_output(&lines) {
            distill_env_output(input)
        } else if is_ls_output(&lines) {
            distill_ls_output(input)
        } else if is_tree_output(&lines) {
            distill_tree_output(input)
        } else if is_find_output(&lines) {
            distill_find_output(input)
        } else if is_grep_output(&lines) {
            distill_grep_output(input)
        } else {
            distill_fallback(segments)
        })
    }
}

const SENSITIVE_PATTERNS: &[&str] = &[
    "SECRET",
    "TOKEN",
    "KEY",
    "PASSWORD",
    // `PASSWD` needs its own entry under segment matching (#559).
    "PASSWD",
    "PASS",
    "AUTH",
    // Whole words, not stems: matching is per segment (#408).
    "CREDS",
    "CREDENTIAL",
    "CREDENTIALS",
    "API_",
    "AWS_",
    "GITHUB_",
    "ANTHROPIC_",
    "DATABASE_URL",
    "REDIS_URL",
    "MONGO_URL",
    "CLIENT_SECRET",
    "ACCESS_KEY",
    "OPENAI_",
    "GEMINI_",
    "PRIVATE_KEY",
];

/// A `grep -n` over a single file: `<lineno>:<text>` with no path. Missed, it
/// fell to the fallback, which dropped 7 of 12 matches (#316). A pattern is the
/// caller's filter; misrouting into the grep distiller is harmless, since it
/// hoists losslessly or hands the input back.
fn is_numbered_single_file_grep(lines: &[&str]) -> bool {
    let mut numbered = 0usize;
    for l in lines {
        let t = l.trim_end();
        if t.is_empty() {
            continue;
        }
        let Some((head, _)) = t.split_once(':') else {
            return false;
        };
        if head.is_empty() || !head.bytes().all(|b| b.is_ascii_digit()) {
            return false;
        }
        numbered += 1;
    }
    numbered >= 3
}

/// Slices here are proven to sit on a char boundary rather than assumed to.
/// A file-level allow used to cover them and hid a real panic elsewhere (#619),
/// so the exemption is per function and says why.
///
/// `find(':')` returns a char boundary.
#[allow(clippy::string_slice)]
fn is_grep_output(lines: &[&str]) -> bool {
    if is_numbered_single_file_grep(lines) {
        return true;
    }
    // grep/ripgrep: `path:content` or `path:line:content`, not error output.
    let grep_count = lines
        .iter()
        .filter(|l| {
            let l = l.trim();
            if l.is_empty() {
                return false;
            }
            // A colon, not a `KEY=value` pair.
            if let Some(pos) = l.find(':') {
                let before = &l[..pos];
                // Not `UPPERCASE_KEY=value`, which is env.
                !before.contains('=')
                    && !before.is_empty()
                    && (before.contains('/') || before.contains('.') || before.contains('\\'))
            } else {
                false
            }
        })
        .count();
    grep_count >= 3
}

fn is_ls_output(lines: &[&str]) -> bool {
    // ls -la: `total N`, then permission strings.
    let first = lines.first().map(|l| l.trim()).unwrap_or("");
    if first.starts_with("total ") {
        let perm_count = lines
            .iter()
            .skip(1)
            .filter(|l| {
                let t = l.trim();
                t.starts_with("drwx")
                    || t.starts_with("-rw")
                    || t.starts_with("lrwx")
                    || t.starts_with("d---")
                    || t.starts_with("----")
                    || t.starts_with("drw-")
                    || t.starts_with("-r-")
                    || t.starts_with("-r--")
            })
            .count();
        perm_count >= 1
    } else {
        false
    }
}

fn is_find_output(lines: &[&str]) -> bool {
    // find: 3+ lines starting with `./` or `/`.
    let count = lines
        .iter()
        .filter(|l| {
            let t = l.trim();
            t.starts_with("./") || (t.starts_with('/') && !t.contains(':'))
        })
        .count();
    count >= 3
}

/// `tree` output, by its closing `N directories, M files` report, which no
/// document quoting a layout prints. Any connector once turned a 127-line guide
/// into `tree: 127 entries` (#236). Without the report (`--noreport`) the
/// connectors must be the shape of the whole output.
fn is_tree_output(lines: &[&str]) -> bool {
    let has_report = lines.iter().rev().take(3).any(|l| {
        let t = l.trim();
        t.starts_with(|c: char| c.is_ascii_digit()) && t.contains("director") && t.contains("file")
    });
    if has_report {
        return true;
    }

    let connectors = lines
        .iter()
        .filter(|l| l.contains("├── ") || l.contains("└── "))
        .count();
    let non_empty = lines.iter().filter(|l| !l.trim().is_empty()).count();
    connectors >= 3 && connectors * 2 > non_empty
}

/// Slices here are proven to sit on a char boundary rather than assumed to.
/// A file-level allow used to cover them and hid a real panic elsewhere (#619),
/// so the exemption is per function and says why.
///
/// `find('=')` returns a char boundary.
#[allow(clippy::string_slice)]
fn is_env_output(lines: &[&str]) -> bool {
    // env: 5+ lines of `UPPERCASE_KEY=value`.
    let count = lines
        .iter()
        .filter(|l| {
            let t = l.trim();
            if let Some(pos) = t.find('=') {
                let key = &t[..pos];
                !key.is_empty()
                    && key
                        .chars()
                        .next()
                        .map(|c| c.is_uppercase())
                        .unwrap_or(false)
                    && key.chars().all(|c| c.is_alphanumeric() || c == '_')
            } else {
                false
            }
        })
        .count();
    count >= 5
}

/// `path:line:content` or `path:content`, split at the first colon as `is_grep_output` does.
fn split_grep_line(line: &str) -> Option<(&str, &str)> {
    let (path, rest) = line.split_once(':')?;
    (!path.is_empty() && (path.contains('/') || path.contains('.'))).then_some((path, rest))
}

/// Close the run of match lines, writing its count directly above its rows. A
/// global count once made a search that found nothing read as `20 matches in
/// 10 files` (#247); no summary may span a line that separates its rows.
fn flush_grep_section(
    out: &mut String,
    section: &mut String,
    matches: &mut usize,
    files: &mut usize,
) {
    if *matches > 0 {
        out.push_str(&format!("grep: {} matches in {} files\n", matches, files));
        out.push_str(section);
    }
    section.clear();
    *matches = 0;
    *files = 0;
}

/// A `grep`/`rg`/`ag` result, which the caller's pattern already filtered.
/// Shape dispatch missed `kubectl logs | grep` and the fallback dropped matches
/// (#326). Env output keeps its own arm: redaction is a security gate, and
/// `grep -i secret .env` needs it.
pub fn distill_user_filtered(input: &str) -> String {
    let lines: Vec<&str> = input.lines().collect();
    if is_env_output(&lines) {
        return distill_env_output(input);
    }
    distill_grep_output(input)
}

/// grep repeats the full path on every match; hoist each path to a header and
/// indent its matches under it. Lossless: header plus line rebuilds the input.
fn distill_grep_output(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut section = String::with_capacity(input.len());
    let mut current: Option<&str> = None;
    let (mut matches, mut files) = (0usize, 0usize);
    let mut parsed_any = false;

    for line in input.lines() {
        let Some((path, rest)) = split_grep_line(line.trim_end()) else {
            // A non-match line ends the run, so the count lands above its own rows.
            flush_grep_section(&mut out, &mut section, &mut matches, &mut files);
            current = None;
            out.push_str(line);
            out.push('\n');
            continue;
        };
        parsed_any = true;
        if current != Some(path) {
            section.push_str(path);
            section.push('\n');
            current = Some(path);
            files += 1;
        }
        section.push_str("  ");
        section.push_str(rest);
        section.push('\n');
        matches += 1;
    }
    flush_grep_section(&mut out, &mut section, &mut matches, &mut files);

    if !parsed_any {
        // Nothing parsed: hand it back rather than claim `no matches` (#247).
        return input.to_string();
    }

    // Never hand back more than we were given.
    if out.len() < input.len() {
        out
    } else {
        input.to_string()
    }
}

fn distill_ls_output(input: &str) -> String {
    let mut files = 0u32;
    let mut dirs = 0u32;
    let mut links = 0u32;
    let mut total = 0u32;
    let mut newest_file: Option<String> = None;

    for line in input.lines().skip(1) {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        total += 1;

        if trimmed.starts_with('d') {
            dirs += 1;
        } else if trimmed.starts_with('l') {
            links += 1;
        } else if trimmed.starts_with('-') {
            files += 1;
        }

        // The last file listed, usually the newest.
        let parts: Vec<&str> = trimmed.split_whitespace().collect();
        if parts.len() >= 9 {
            // The last columns are the name, spaces and all.
            let filename = parts[8..].join(" ");
            if !filename.starts_with('.') || filename.len() > 1 {
                newest_file = Some(filename);
            }
        }
    }

    let mut out = format!(
        "ls: {} items | {} files, {} dirs, {} links",
        total, files, dirs, links
    );

    if let Some(ref name) = newest_file {
        out.push_str(&format!(" | last: {}", name));
    }

    out
}

/// Slices here are proven to sit on a char boundary rather than assumed to.
/// A file-level allow used to cover them and hid a real panic elsewhere (#619),
/// so the exemption is per function and says why.
///
/// `end` is built from `char_indices` plus `len_utf8`, so it is a boundary by
/// construction, and `..=i` closes on a one byte `/` from `rfind`. The loop
/// body says the same where it does the work.
#[allow(clippy::string_slice)]
/// The longest shared directory prefix, cut at a `/` so the rest stays a valid path; empty for
/// none.
fn common_dir_prefix(paths: &[&str]) -> String {
    let Some(first) = paths.first() else {
        return String::new();
    };
    let mut end = first.len();
    for p in &paths[1..] {
        // Char boundaries, since `end` slices.
        let shared = first
            .char_indices()
            .zip(p.chars())
            .take_while(|((_, a), b)| a == b)
            .map(|((i, a), _)| i + a.len_utf8())
            .last()
            .unwrap_or(0);
        end = end.min(shared);
        if end == 0 {
            return String::new();
        }
    }
    first[..end]
        .rfind('/')
        .map_or(String::new(), |i| first[..=i].to_string())
}

/// A `find` listing is the answer: hoist the shared directory prefix (about 73%
/// of the bytes) and print each path relative to it. Lossless; a summary once
/// dropped every path.
fn distill_find_output(input: &str) -> String {
    let paths: Vec<&str> = input
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && *l != ".")
        .collect();

    let prefix = common_dir_prefix(&paths);
    if prefix.is_empty() {
        return input.to_string();
    }

    let mut out = format!("find: {} paths under {}\n", paths.len(), prefix);
    for p in &paths {
        out.push_str(p.strip_prefix(prefix.as_str()).unwrap_or(p));
        out.push('\n');
    }
    // A shallow prefix costs more than it saves: hand back the input.
    if out.len() < input.len() {
        out
    } else {
        input.to_string()
    }
}

fn distill_tree_output(input: &str) -> String {
    let summary_line = input.lines().find(|l| {
        let t = l.trim();
        t.contains("director") && t.contains("file")
    });

    // Top-level items: `├── name` or `└── name` with no leading space.
    let top_dirs: Vec<&str> = input
        .lines()
        .filter(|l| {
            let t = l.trim_start();
            (t.starts_with("├── ") || t.starts_with("└── "))
                && !l.starts_with("│")
                && !l.starts_with("    ")
        })
        .filter_map(|l| {
            let t = l.trim_start();
            let name = t.trim_start_matches("├── ").trim_start_matches("└── ");
            if name.is_empty() { None } else { Some(name) }
        })
        .collect();

    let mut out = if let Some(summary) = summary_line {
        format!("tree: {}", summary.trim())
    } else {
        let total = input.lines().count();
        format!("tree: {} entries", total)
    };

    if !top_dirs.is_empty() {
        let shown: Vec<&str> = top_dirs.iter().take(8).copied().collect();
        out.push_str(&format!("\n  top: {}", shown.join(", ")));
        if top_dirs.len() > 8 {
            out.push_str(&format!(" +{} more", top_dirs.len() - 8));
        }
    }

    out
}

/// `KEY` is the weakest pattern: `ssh_key`, `primary_key` and HCL map lookups
/// match it. True when it is the only pattern that matched, the only case where
/// the value gets a say; `ANTHROPIC_API_KEY` also matches stronger ones (#486).
fn only_the_key_pattern_matched(key: &str) -> bool {
    let k = key.trim().trim_start_matches("export ").trim();
    if k.is_empty() || !k.chars().all(|c| c.is_alphanumeric() || c == '_') {
        return false;
    }
    let upper = k.to_uppercase();
    let segments: Vec<&str> = upper.split('_').filter(|s| !s.is_empty()).collect();
    let Some(first) = segments.first() else {
        return false;
    };
    !SENSITIVE_PATTERNS.iter().any(|p| {
        if *p == "KEY" {
            return false;
        }
        match p.strip_suffix('_') {
            Some(prefix) => *first == prefix,
            None if p.contains('_') => {
                let want: Vec<&str> = p.split('_').collect();
                segments.windows(want.len()).any(|w| w == want.as_slice())
            }
            None => segments.iter().any(|s| s == p || s.ends_with(p)),
        }
    })
}

/// A value that carries no secret, so redacting it only destroys the line: a
/// lowercase identifier with no entropy, as `*_key` usually holds in HCL
/// (#486). Anything else stays redacted. Hiding a value that did not need
/// hiding is recoverable; printing a secret is not.
fn looks_like_plain_identifier(value: &str) -> bool {
    let v = value.trim().trim_matches(['"', '\'']).trim();
    if v.is_empty() || v.len() >= 40 {
        return false;
    }
    let mut chars = v.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_ascii_lowercase() || first.is_ascii_digit()) {
        return false;
    }
    v.chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-'))
        && !looks_like_token_literal(v)
        && !v.split(['.', '_', '-']).any(|run| {
            run.len() >= MIN_SECRET_RUN
                && run.bytes().any(|b| b.is_ascii_digit())
                && run.bytes().any(|b| b.is_ascii_lowercase())
        })
}

/// A count (`3`, `3/10`) is a score, not a secret, and so is a run of them:
/// `8,skipping=1`, a leading count then `key=number` pairs. Narrower than the
/// identifier rule, which would pass `hunter2` (#559, #1232).
fn looks_like_count(value: &str) -> bool {
    let v = value.trim().trim_matches(['"', '\'']).trim();
    let digits = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit());
    let count = |s: &str| match s.split_once('/') {
        Some((done, total)) => digits(done) && digits(total),
        None => digits(s),
    };
    let pair = |s: &str| {
        s.split_once('=').is_some_and(|(k, n)| {
            !k.is_empty() && k.chars().all(|c| c.is_ascii_alphabetic() || c == '_') && count(n)
        })
    };
    let mut parts = v.split(',');
    let first = parts.next().unwrap_or_default();
    // The leading count is required: without it `pass=Winter=2026` reads as a pair.
    count(first) && parts.all(pair)
}

/// A bare `pass`, more often a counter than a credential; `DB_PASS` stays strong.
fn is_bare_pass(key: &str) -> bool {
    let k = key.trim().trim_start_matches("export ").trim();
    k.eq_ignore_ascii_case("pass")
}

/// A key that measures or reports on a credential instead of holding one:
/// `token_limit`, `token_count`, `models_noauth` (#1022, #1009). Only a whole
/// segment counts, so `APP_TOKEN` and `DB_AUTH` stay strong (review of #865), and
/// only at the end or before a unit, so `API_TOKEN_TTL_SECRET` stays hidden (#1049).
fn describes_a_credential(key: &str) -> bool {
    const WORDS: &[&str] = &[
        "COUNT", "LIMIT", "MAX", "MIN", "SIZE", "LEN", "LENGTH", "NUM", "TOTAL", "BUDGET", "TTL",
        "STATUS", "NOAUTH",
    ];
    // Not `CODE`: `AUTH_CODE=123456` is a one-time password.
    let k = key
        .trim()
        .trim_start_matches("export ")
        .trim()
        .to_uppercase();
    const UNITS: &[&str] = &["MS", "SECS", "SECONDS", "MINUTES", "HOURS", "DAYS", "BYTES"];
    let mut segments = k.rsplit('_');
    match segments.next() {
        Some(last) if UNITS.contains(&last) => segments.next().is_some_and(|s| WORDS.contains(&s)),
        Some(last) => WORDS.contains(&last),
        None => false,
    }
}

/// A key that names what a credential grants, `token_policies` or `oauth_scopes`
/// (#1043). Only the last segment counts, so `VAULT_ROLE_SECRET_ID` still holds a
/// secret (#1044 review), and only with a value of plain names.
fn names_a_grant(key: &str) -> bool {
    const WORDS: &[&str] = &["POLICY", "POLICIES", "SCOPE", "SCOPES", "ROLE", "ROLES"];
    let k = key
        .trim()
        .trim_start_matches("export ")
        .trim()
        .to_uppercase();
    k.rsplit('_').next().is_some_and(|s| WORDS.contains(&s))
}

/// A key that is only a provider prefix with nothing after it, `openai` or
/// `anthropic`: in `pip freeze` that is a package name, not a variable (#1039).
fn names_only_a_provider(key: &str) -> bool {
    let k = key.trim().to_uppercase();
    !k.contains('_') && SENSITIVE_PATTERNS.contains(&format!("{k}_").as_str())
}

/// A version, `2.9.0` or `==1.0.0rc1.dev1`: two or more dotted numbers, then
/// release tags, each with its number. A bare integer is not one, so `api=123456`
/// stays hidden, and neither is free text or a local label after the numbers
/// (review of #1041).
fn looks_like_version(value: &str) -> bool {
    let v = value
        .trim()
        .trim_start_matches('=')
        .trim()
        .trim_matches(['"', '\'']);
    let head = v
        .split(|c: char| !(c.is_ascii_digit() || c == '.'))
        .next()
        .unwrap_or("");
    let parts: Vec<&str> = head.trim_end_matches('.').split('.').collect();
    if parts.len() < 2 || parts.iter().any(|p| p.is_empty()) {
        return false;
    }
    // PEP 440 and semver pre, post and dev tags, lowercase as both print them.
    let mut rest = v.strip_prefix(head).unwrap_or(v);
    while !rest.is_empty() {
        let Some(after) = ["alpha", "beta", "post", "pre", "dev", "rc", "a", "b"]
            .iter()
            .find_map(|t| rest.trim_start_matches(['-', '.']).strip_prefix(t))
        else {
            return false;
        };
        rest = after
            .trim_start_matches('.')
            .trim_start_matches(|c: char| c.is_ascii_digit());
    }
    true
}

/// An integer, alone or leading code: a conditional, a comment or arithmetic
/// (`100000 if p else 8000`, `12 # total`, `100000 * 2`). A word may not follow,
/// so `"123 correct horse"` stays a password (review of #1028).
fn leads_with_an_integer(value: &str) -> bool {
    let v = value.trim().trim_end_matches([',', ';']).trim_end();
    let inner = v
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .or_else(|| v.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')));
    // A quoted value is a string, so only digits; code needs no quotes.
    let (body, code) = inner.map_or((v, true), |s| (s, false));
    let rest = body.trim_start_matches(|c: char| c.is_ascii_digit());
    // A conditional or a comment may carry a credential of its own, `12 # API_TOKEN=x`,
    // so neither an assignment, a field nor a long literal word may appear in it
    // (review of #1028).
    let holds_nothing = |r: &str| {
        !r.contains(['=', ':'])
            && !r
                .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
                .any(|w| {
                    w.len() >= 16
                        && (w.chars().any(|c| c.is_ascii_digit())
                            || (w.chars().any(|c| c.is_ascii_uppercase())
                                && w.chars().any(|c| c.is_ascii_lowercase())))
                })
    };
    let code_follows = |r: &str| {
        let r = r.trim_start();
        ((r.starts_with("if ") || r.starts_with('#') || r.starts_with("//")) && holds_nothing(r))
            // An operator, or `123 456` would pass as a number.
            || (r.starts_with(|c: char| "+-*/%".contains(c))
                && r.chars()
                    .all(|c| c.is_ascii_digit() || c.is_whitespace() || "+-*/%()".contains(c)))
    };
    rest.len() < body.len()
        && (rest.is_empty()
            || (code && rest.starts_with(char::is_whitespace) && code_follows(rest)))
}

/// A brace expression or a Python lambda is code, not a value: React's
/// `key={item}` came back as invalid TSX (#530), and `key=lambda t: t[0]` lost
/// the comparator of a sort (#908). Only for the weak `KEY` pattern, so a JSON
/// credential stays redacted.
fn looks_like_code_expression(value: &str) -> bool {
    let value = value.trim_start();
    value.starts_with('{')
        || value
            .trim_start_matches('(')
            .strip_prefix("lambda")
            .is_some_and(|rest| rest.starts_with(|c: char| c.is_whitespace() || c == ':'))
}

/// A balanced parenthesized reference or expression is code, not a literal:
/// `(value).strip()`, `(value or "")` and `("a" if ok else "b")`.
/// Non-empty strings and credential-shaped identifiers stay redacted.
fn looks_like_parenthesized_code(key: &str, value: &str) -> bool {
    let mut value = value.trim();
    for _ in 0..MAX_PARENTHESES_DEPTH {
        let Some((inner, tail)) = parenthesized_group(value) else {
            return false;
        };
        if !is_safe_member_chain_tail(tail) {
            return false;
        }

        let inner = inner.trim();
        let candidate = format!("{inner}{tail}");
        // A bare `(name)` is a plain value, so only the weak `KEY` lets it through; the
        // `or ""` fallback and one-character conditional hold no literal for any key.
        if (only_the_key_pattern_matched(key) && is_safe_code_identifier(inner))
            || looks_like_empty_string_fallback(inner)
            || looks_like_short_conditional(inner)
        {
            return true;
        }
        if !candidate.starts_with('(') && redact_assignment(key, &candidate).is_none() {
            return true;
        }
        if !inner.starts_with('(') {
            return false;
        }
        value = inner;
    }
    false
}

fn parenthesized_group(value: &str) -> Option<(&str, &str)> {
    if !value.starts_with('(') {
        return None;
    }
    let mut depth = 0usize;
    let mut quote = None;
    let mut escaped = false;
    for (index, ch) in value.char_indices() {
        if let Some(delimiter) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == delimiter {
                quote = None;
            }
            continue;
        }
        if matches!(ch, '\'' | '"' | '`') {
            quote = Some(ch);
            continue;
        }
        match ch {
            '(' => {
                depth = depth.checked_add(1)?;
                if depth > MAX_PARENTHESES_DEPTH {
                    return None;
                }
            }
            ')' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some((value.get(1..index)?, value.get(index + 1..)?));
                }
            }
            _ => {}
        }
    }
    None
}

fn is_safe_member_chain_tail(tail: &str) -> bool {
    let mut rest = tail.trim();
    if rest.is_empty() {
        return true;
    }

    loop {
        let Some(after_dot) = rest.strip_prefix('.') else {
            return false;
        };
        let Some(first) = after_dot.chars().next() else {
            return false;
        };
        if !(first.is_ascii_alphabetic() || first == '_') {
            return false;
        }
        let name_end = after_dot
            .char_indices()
            .take_while(|(_, ch)| ch.is_ascii_alphanumeric() || *ch == '_')
            .last()
            .map_or(0, |(index, ch)| index + ch.len_utf8());
        let Some(after_name) = after_dot.get(name_end..) else {
            return false;
        };
        rest = after_name;
        if let Some(after_call) = rest.strip_prefix("()") {
            rest = after_call;
        }
        rest = rest.trim_start();
        if rest.is_empty() {
            return true;
        }
    }
}

fn is_safe_code_identifier(value: &str) -> bool {
    !value.starts_with(['"', '\'', '`'])
        && looks_like_plain_identifier(value)
        && !is_a_secret_value(value, true)
        && !looks_like_token_literal(value)
}

fn looks_like_empty_string_fallback(value: &str) -> bool {
    [" or ", " || ", " ?? "].iter().any(|operator| {
        value.split_once(operator).is_some_and(|(name, fallback)| {
            is_safe_code_identifier(name.trim()) && matches!(fallback.trim(), "\"\"" | "''")
        })
    })
}

fn looks_like_short_conditional(value: &str) -> bool {
    let Some((chosen, remainder)) = value.split_once(" if ") else {
        return false;
    };
    let Some((condition, alternate)) = remainder.split_once(" else ") else {
        return false;
    };
    is_single_character_string(chosen.trim())
        && is_safe_code_identifier(condition.trim())
        && is_single_character_string(alternate.trim())
}

fn is_single_character_string(value: &str) -> bool {
    let value = value.trim();
    let Some(quote) = value.chars().next().filter(|ch| matches!(ch, '\'' | '"')) else {
        return false;
    };
    value
        .strip_prefix(quote)
        .and_then(|inner| inner.strip_suffix(quote))
        .is_some_and(|inner| inner.len() == 1 && !inner.contains('\\'))
}

/// A tuple or list of plain identifiers is a set of field names, not a secret:
/// `KEY = ("trace", "seq")` hid the only definition of the name (#974). Each
/// element has to pass the same test a bare `KEY` value does, so a mixed-case or
/// long element stays redacted. Only for the weak `KEY` pattern.
fn looks_like_list_of_names(value: &str) -> bool {
    let v = value.trim().trim_end_matches([',', ';']).trim_end();
    let Some(inner) = v
        .strip_prefix('(')
        .and_then(|r| r.strip_suffix(')'))
        .or_else(|| v.strip_prefix('[').and_then(|r| r.strip_suffix(']')))
    else {
        return false;
    };
    let inner = inner.trim().trim_end_matches(',');
    !inner.is_empty() && inner.split(',').all(looks_like_plain_identifier)
}

/// A bracketed list of quoted strings, `['a', "b"]`: the offset just past its
/// `]` and its elements. `None` for anything else, an escape included, so an
/// unusual value keeps the wider cut (#1307).
#[allow(clippy::string_slice)]
fn quoted_list(text: &str) -> Option<(usize, Vec<&str>)> {
    let skip = |at: usize| at + text[at..].len() - text[at..].trim_start().len();
    let mut at = skip(text.strip_prefix('[').map(|_| 1)?);
    let mut items = Vec::new();
    loop {
        let quote = text[at..]
            .chars()
            .next()
            .filter(|c| matches!(c, '"' | '\''))?;
        let end = at + 1 + text[at + 1..].find(quote)?;
        let item = &text[at + 1..end];
        if item.contains('\\') {
            return None;
        }
        items.push(item);
        at = skip(end + 1);
        match text[at..].chars().next()? {
            ',' => at = skip(at + 1),
            ']' => return Some((at + 1, items)),
            _ => return None,
        }
    }
}

/// A list of short labels, `['basicAuth']` or `['gw:authz(Deny,3)', 'none']`, as a
/// scan prints under `auth` or a grant key (#1307). A label is short, and a run
/// mixing letters and digits ends it at six characters, so `['hunter2']` stays
/// hidden.
fn is_label_list(value: &str) -> bool {
    let v = value.trim();
    let Some((end, items)) = quoted_list(v) else {
        return false;
    };
    let label = |s: &&str| {
        !s.is_empty()
            && s.len() <= MAX_LABEL_LEN
            && s.chars().all(|c| {
                c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ':' | '(' | ')' | ',')
            })
            && !looks_like_token_literal(s)
            && !s.split(|c: char| !c.is_ascii_alphanumeric()).any(|run| {
                run.len() >= MIN_LABEL_SECRET_RUN
                    && run.bytes().any(|b| b.is_ascii_digit())
                    && run.bytes().any(|b| b.is_ascii_alphabetic())
            })
    };
    v.get(end..).is_some_and(is_only_punctuation) && items.iter().all(label)
}

fn looks_like_token_literal(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    BARE_TOKEN.is_match(value)
        || [
            "sk-ant-",
            "github_pat_",
            "ghp_",
            "gho_",
            "ghu_",
            "ghs_",
            "ghr_",
            "xoxb-",
            "xoxp-",
        ]
        .iter()
        .any(|prefix| lower.starts_with(prefix))
}

/// Database and cache schemes, whose path names a database, never a secret.
/// An `https` path can be the secret itself, as in a Slack webhook (#946 review).
const CONNECTION_SCHEMES: &[&str] = &[
    "postgres",
    "postgresql",
    "mysql",
    "mariadb",
    "redis",
    "rediss",
    "mongodb",
    "mongodb+srv",
];

/// A connection URL with no userinfo, query or fragment names a location and
/// holds no secret (#894). `postgres://app:pw@db/x` and `?token=` stay
/// redacted. Only for `*_URL` keys and `CONNECTION_SCHEMES`.
fn is_a_url_without_credentials(key: &str, literal: &str) -> bool {
    let url = literal.trim().trim_end_matches([',', ';']);
    key.trim().to_uppercase().ends_with("_URL")
        && url.split_once("://").is_some_and(|(scheme, rest)| {
            CONNECTION_SCHEMES.contains(&scheme.to_ascii_lowercase().as_str())
                && !rest.is_empty()
                && !rest.contains(['?', '#'])
                && !rest.contains(char::is_whitespace)
                // Userinfo is allowed only when its password is a stand-in (#1210).
                && rest.split_once('@').is_none_or(|(userinfo, host)| {
                    !host.contains('@')
                        && userinfo
                            .split_once(':')
                            .is_some_and(|(_, pw)| is_placeholder_password(pw))
                })
        })
}

/// An http(s) URL that is a host, or a host and a short lowercase path, under any key:
/// `API = "https://api.example.com"` names who is called (#1262). A webhook carries
/// its secret in the path (`/services/T0/B0/Xyz`), and a mixed-case, long or numeric
/// segment, userinfo, a query or a fragment keeps it hidden.
fn is_a_bare_endpoint(literal: &str) -> bool {
    let url = literal.trim().trim_end_matches([',', ';']);
    let Some(rest) = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
    else {
        return false;
    };
    let mut parts = rest.trim_end_matches('/').split('/');
    let host = parts.next().unwrap_or_default();
    !host.is_empty()
        && !rest.contains(['@', '?', '#'])
        && !rest.contains(char::is_whitespace)
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':'))
        && parts.all(|seg| {
            !seg.is_empty()
                && seg.len() <= MAX_ENDPOINT_SEGMENT
                && seg.chars().all(|c| {
                    c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_' | '.')
                })
                && seg.chars().any(|c| c.is_ascii_lowercase())
        })
}

/// A key that says it holds a variable's name (`TOKEN_ENV`, `SECRET_VAR`), over an
/// upper-case name with an underscore: `"EXAMPLE_TOKEN"` is where the token is read
/// from, not the token (#1262). Base32 secrets are upper case too, so both must agree.
fn names_a_variable(key: &str, literal: &str) -> bool {
    let k = key.trim().to_uppercase();
    let v = literal.trim();
    ["_ENV", "_VAR", "_ENV_VAR", "_VARIABLE"]
        .iter()
        .any(|s| k.ends_with(s))
        && v.contains('_')
        && v.starts_with(|c: char| c.is_ascii_uppercase())
        && v.chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
        && v.split('_')
            .all(|seg| !seg.is_empty() && seg.chars().any(|c| c.is_ascii_uppercase()))
}

/// An absolute or `~/` path names where a secret lives, not the secret (#950).
/// The shape alone is weak evidence, since base64 can open with `/`
/// (`/Ab3dEf/Gh4jKlMn`), so the key has to agree: one that names a file
/// (`*_FILE`, `*_PATH`, `*_DIR`) takes any path shape below, the weak bare
/// `KEY` only an all-lowercase path, and every other key none.
fn names_a_path(key: &str, literal: &str) -> bool {
    let k = key.trim().to_uppercase();
    let names_a_file = ["_FILE", "_PATH", "_DIR"].iter().any(|s| k.ends_with(s));
    let lowercase_only = !literal.chars().any(|c| c.is_ascii_uppercase());
    if !(names_a_file || (only_the_key_pattern_matched(key) && lowercase_only)) {
        return false;
    }
    is_a_path_shape(literal.trim().trim_end_matches([',', ';']))
}

/// `/a/b` or `~/x` whose segments are path characters and none reads as random.
fn is_a_path_shape(v: &str) -> bool {
    let Some(rest) = v.strip_prefix("~/").or_else(|| v.strip_prefix('/')) else {
        return false;
    };
    let segments: Vec<&str> = rest.split('/').collect();
    let path_chars = |s: &str| {
        !s.is_empty()
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
    };
    let random = |s: &str| {
        s.len() >= 12
            && s.chars().any(|c| c.is_ascii_uppercase())
            && s.chars().any(|c| c.is_ascii_lowercase())
            && s.chars().any(|c| c.is_ascii_digit())
    };
    (segments.len() >= 2 || v.starts_with("~/"))
        && segments.iter().all(|s| path_chars(s) && !random(s))
}

/// A quoted argument that says where a value comes from rather than holding it
/// (#1251), and a callee that reads from there: an environment variable name with an
/// underscore (`"API_TOKEN"`; base32 has none) under `environ`, `getenv` or `get`; a
/// path or lowercase file name (`"cfg.txt"`) under `open`, `read`, `load`, `file` or
/// `path`; a prompt ending in `:` or `?` with no digit under `input`, `prompt`, `ask`
/// or `getpass`. `str("summer.txt")` and `"hunter2"` anywhere can be the credential.
fn names_a_source(callee: &str, literal: &str) -> bool {
    let reads = |verbs: &[&str]| verbs.iter().any(|w| callee.contains(w));
    let v = literal.trim();
    let env_name = v.contains('_')
        && v.starts_with(|c: char| c.is_ascii_uppercase())
        && v.chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
        && v.split('_')
            .all(|seg| !seg.is_empty() && seg.chars().any(|c| c.is_ascii_uppercase()));
    let file_name = v.len() <= MAX_SOURCE_FILE_NAME
        && v.rsplit_once('.').is_some_and(|(stem, ext)| {
            (1..=MAX_FILE_EXTENSION).contains(&ext.len())
                && ext.chars().all(|c| c.is_ascii_lowercase())
                && stem.chars().all(|c| {
                    c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '-' | '.')
                })
        });
    let prompt = v.ends_with([':', '?'])
        && v.chars().any(|c| c.is_ascii_alphabetic())
        && v.chars()
            .all(|c| c.is_ascii_alphabetic() || matches!(c, ' ' | ':' | '?' | '-' | '\'' | '.'));
    (env_name && reads(&["env", "get"]))
        || ((file_name || is_a_path_shape(v)) && reads(&["open", "read", "load", "file", "path"]))
        || (prompt && reads(&["input", "prompt", "ask", "getpass"]))
}

/// A shell expansion names a value instead of holding one, so it applies to
/// every pattern (#532). The `$` must be unquoted and open an expansion or a
/// name: `PASSWORD=$3cr3t!` is a literal and stays redacted.
fn looks_like_shell_expansion(value: &str) -> bool {
    let Some(rest) = value.trim_start().strip_prefix('$') else {
        return false;
    };
    rest.starts_with(['(', '{']) || rest.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
}

/// Source that names a value instead of holding one: a call or a null
/// literal, for every pattern (#783). Not a dotted reference, which looks like a
/// JWT; a credential never ends in `)` or `]`. A quote only around an argument
/// that names a source, so `decrypt("ghp_real")` stays redacted. A bare identifier is excluded, since
/// `hunter2` has that shape (#559).
fn references_instead_of_holding(value: &str) -> bool {
    let v = value.trim().trim_end_matches([',', ';']).trim();
    if v.is_empty() {
        return false;
    }
    // A keyword is the whole value, so this runs before the shape rules.
    const NULLISH: &[&str] = &["none", "null", "nil", "undefined", "true", "false"];
    if NULLISH.iter().any(|k| v.eq_ignore_ascii_case(k)) {
        return true;
    }
    if !v.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') {
        return false;
    }
    // The call or subscript is the guard against a dotted credential; never relax it
    // to "contains a dot". `env[name]` reads a value like a call does (#1251).
    if !((v.ends_with(')') && v.contains('(')) || (v.ends_with(']') && v.contains('['))) {
        return false;
    }
    // What the #783 charset accepts is delivered exactly as before, so this
    // change can only widen what passes, never hide what used to pass.
    if v.chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '(' | ')' | '[' | ']'))
    {
        return true;
    }
    // Outside the brackets only a call chain may appear, so `a.b().c()` is
    // one reference and `f(x) g(secret)` is not. Inside, colons, commas and
    // spaces are arguments (#980), and a quoted argument only when it names a
    // source (#1251).
    let mut depth = 0usize;
    let mut args = String::new();
    // The name right before each open bracket: what reads the quoted argument.
    let mut word = String::new();
    // `getpass ("Password: ")`: a space before the bracket keeps the name (#1269 review).
    let mut after_space = false;
    let mut callees: Vec<String> = Vec::new();
    let mut chars = v.chars();
    while let Some(c) = chars.next() {
        if depth > 0 && !matches!(c, '"' | '\'' | '`') {
            args.push(c);
        }
        if c.is_ascii_alphanumeric() || c == '_' {
            if std::mem::take(&mut after_space) {
                word.clear();
            }
            word.push(c.to_ascii_lowercase());
        } else if c.is_whitespace() {
            after_space = true;
        } else if !matches!(c, '(' | '[') {
            word.clear();
            after_space = false;
        } else {
            after_space = false;
        }
        match c {
            '"' | '\'' | '`' => {
                let literal: String = chars.by_ref().take_while(|&q| q != c).collect();
                let callee = callees.last().map(String::as_str).unwrap_or_default();
                if depth == 0 || !names_a_source(callee, &literal) {
                    return false;
                }
            }
            '(' | '[' => {
                depth += 1;
                callees.push(std::mem::take(&mut word));
            }
            ')' | ']' => {
                depth = depth.saturating_sub(1);
                callees.pop();
            }
            _ if depth == 0
                && !(c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '[' | ']' | ':')) =>
            {
                return false;
            }
            _ => {}
        }
    }
    // A long argument word with a digit or mixed case is a literal however it is
    // spelled, bare or as a symbol: `String(:sk_live_...)` holds the credential it
    // names. Only arguments: a long CamelCase class name is a callee.
    let holds_a_literal = args
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
        .any(|w| {
            w.len() >= 16
                && (w.chars().any(|c| c.is_ascii_digit())
                    || (w.chars().any(|c| c.is_ascii_uppercase())
                        && w.chars().any(|c| c.is_ascii_lowercase())))
        });
    depth == 0 && !holds_a_literal
}

/// Source whose value starts on a later line or is a pattern, never a literal on
/// this one (#1113): a lone `[`, `(` or `{`, a call left open at the end of the
/// line (`re.compile(`), or a regex constructor, whose argument is a pattern.
fn opens_code_on_a_later_line(value: &str) -> bool {
    let v = value.trim().trim_end_matches([',', ';']).trim();
    if matches!(v, "[" | "(" | "{") {
        return true;
    }
    // A qualified name with no digit, so `PASSWORD=abc123(` stays hidden.
    let callee = |s: &str| {
        (s.contains('.') || s.contains("::"))
            && s.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
            && s.chars()
                .all(|c| c.is_ascii_alphabetic() || matches!(c, '_' | '.' | ':'))
    };
    if v.strip_suffix('(').is_some_and(callee) {
        return true;
    }
    const REGEX: &[&str] = &[
        "re.compile(",
        "regex.compile(",
        "Regex::new(",
        "RegExp(",
        "new RegExp(",
    ];
    let Some(args) = REGEX
        .iter()
        .find_map(|p| v.strip_prefix(p))
        .and_then(|a| a.strip_suffix(')'))
    else {
        return false;
    };
    // The constructor is the whole value: one pattern literal, then flags at most, so
    // `re.compile("x").sub("", decrypt("..."))` is judged as the expression it is
    // (#1139 review).
    let literal = args.trim_start_matches(['r', 'b']);
    let Some(quote) = literal.chars().next().filter(|c| matches!(c, '"' | '\'')) else {
        return false;
    };
    let Some(flags) = literal
        .get(1..)
        .and_then(|body| body.find(quote).and_then(|end| body.get(end + 1..)))
    else {
        return false;
    };
    flags
        .chars()
        .all(|c| c.is_ascii_alphabetic() || matches!(c, '_' | '.' | '|' | ',' | ' '))
}

/// SQL's `excluded.<column>` in an upsert, or a trigger's `new.` / `old.`, naming
/// the key's own column: `limit = excluded.limit` (#1119). Only these row names:
/// `api_key = cfg.api_key` stays hidden, as the #784 review decided.
fn references_its_own_name(key: &str, value: &str) -> bool {
    let v = value.trim().trim_end_matches([',', ';']).trim();
    v.split_once('.').is_some_and(|(row, column)| {
        ["excluded", "new", "old"]
            .iter()
            .any(|r| row.eq_ignore_ascii_case(r))
            && column.eq_ignore_ascii_case(key.trim())
    })
}

/// A quoted English sentence: four or more all-letter words that end in `.`, `!` or `?`,
/// or carry a comma after a word. Advice and help text under `private_key` (#1209). A
/// passphrase of bare words has no punctuation, and any digit or symbol rules it out.
fn is_quoted_prose(text: &str) -> bool {
    let text = text.trim();
    let words: Vec<&str> = text.split_whitespace().collect();
    let punctuated = text.ends_with(['.', '!', '?']) || words.iter().any(|w| w.ends_with(','));
    words.len() >= MIN_PROSE_WORDS
        && punctuated
        && words.iter().all(|w| {
            let word = w.trim_end_matches(['.', ',', '!', '?', ';']);
            // A chunk of bare punctuation is not a word: `hunter , , !` is one word.
            word.chars().any(|c| c.is_ascii_alphabetic())
                && word.chars().all(|c| c.is_ascii_alphabetic() || c == '\'')
        })
}

/// One line's redaction decision and its replacement, shared by both callers:
/// two copies of the application diverged once (#486). `None` delivers the
/// line as written.
fn redact_assignment(key: &str, value: &str) -> Option<String> {
    // The value carries its delimiters and punctuation, so `apiKey = "",` must read as empty
    // (#726).
    let quoted = quoted_value(value);
    let (literal, tail) = quoted.map_or((value, ""), |(_, inner, tail)| (inner, tail));
    // The tail decides whether the empty literal is the whole value:
    // `API_KEY=""sk-secret"` is not empty. `==`, `===`, `=>` or `=~` after a space
    // is an operator (#893); without a space it may start a password (review of
    // #900).
    let operator = key.ends_with(char::is_whitespace) && value.starts_with(['=', '>', '~']);
    if operator
        || !is_sensitive_key(key)
        || (literal.trim().is_empty() && is_only_punctuation(tail))
        || looks_like_shell_expansion(value)
        || references_instead_of_holding(value)
        || opens_code_on_a_later_line(value)
        || references_its_own_name(key, value)
        || looks_like_parenthesized_code(key, value)
        || (is_a_url_without_credentials(key, literal) && is_only_punctuation(tail))
        || (names_a_path(key, literal) && is_only_punctuation(tail))
        || (is_a_bare_endpoint(literal) && is_only_punctuation(tail))
        || (names_a_variable(key, literal) && is_only_punctuation(tail))
        || (quoted.is_some() && is_only_punctuation(tail) && is_quoted_prose(literal))
    {
        return None;
    }
    // The value gets a say only when `KEY` alone matched, or `sk-ant-abc123` passes.
    if only_the_key_pattern_matched(key)
        && (looks_like_plain_identifier(value)
            || looks_like_code_expression(value)
            || looks_like_list_of_names(value))
    {
        return None;
    }
    // Only a count, and only for the bare key (#559).
    if is_bare_pass(key) && looks_like_count(value) {
        return None;
    }
    if describes_a_credential(key) && leads_with_an_integer(value) {
        return None;
    }
    // A bare number under a `*_URL` key is a count, `grep -c` of the name in a file,
    // never a connection string (#1144). Other keys keep it: `PASSWORD=123456`.
    if key.trim().to_uppercase().ends_with("_URL") && looks_like_count(value) {
        return None;
    }
    if names_a_grant(key) && (looks_like_plain_identifier(value) || looks_like_list_of_names(value))
    {
        return None;
    }
    if names_only_a_provider(key) && looks_like_version(value) {
        return None;
    }
    if (key.trim().eq_ignore_ascii_case("auth") || names_a_grant(key)) && is_label_list(value) {
        return None;
    }
    // Spacing and quotes survive, so the line still parses.
    let lead: String = value.chars().take_while(|c| c.is_whitespace()).collect();
    Some(match quoted {
        Some((q, _, tail)) if is_only_punctuation(tail) || is_a_later_word(tail) => {
            format!("{lead}{q}[REDACTED]{q}{tail}")
        }
        Some((q, _, _)) => format!("{lead}{q}[REDACTED]{q}"),
        None => format!("{lead}[REDACTED]"),
    })
}

/// Whether what follows a closing quote starts a new shell word with no literal,
/// such as the command in `API_TOKEN="x" ./bin/app serve &` (review of #904).
/// Glued text, another quote or a later `NAME=value` stay hidden.
fn is_a_later_word(tail: &str) -> bool {
    tail.starts_with(char::is_whitespace)
        && !tail.contains(['"', '\'', '`'])
        && tail
            .split_whitespace()
            .all(|w| shell_assignment(w).is_none())
}

/// Whether what follows a closing quote is only syntax; otherwise redact.
fn is_only_punctuation(tail: &str) -> bool {
    tail.chars()
        .all(|c| c.is_whitespace() || matches!(c, ',' | ';' | ')' | ']' | '}'))
}

/// A quoted value's parts: quote, literal, and what trails it, so `apiKey = ""`
/// reads as empty and keeps its comma (#726). Unterminated: the rest is the
/// literal. Quote characters are one ASCII byte.
#[allow(clippy::string_slice)]
fn quoted_value(value: &str) -> Option<(char, &str, &str)> {
    let body = value.trim_start();
    let quote = body.chars().next().filter(|c| matches!(c, '"' | '\''))?;
    let rest = &body[1..];
    Some(match rest.find(quote) {
        Some(end) => (quote, &rest[..end], &rest[end + 1..]),
        None => (quote, rest, ""),
    })
}

/// One line with its credentials replaced and the count; `None` delivers it as written.
fn redact_line(line: &str) -> Option<(String, u32)> {
    match redact_shell_words(line) {
        Some(words) => words,
        None => redact_whole_value(line)
            .or_else(|| redact_later_credential(line))
            .or_else(|| redact_after_operator(line)),
    }
}

/// A credential assigned mid-line, after `export`, a shell operator or another
/// assignment in the same run (#909). `INFO done token=abc` has none of that
/// context. Operators split even when glued, a quoted value is judged whole
/// (review of #913), and the value is hidden from `=` to the end of the line.
#[allow(clippy::string_slice)]
fn redact_after_operator(line: &str) -> Option<(String, u32)> {
    let mut in_shell = false;
    let mut out = String::new();
    let mut copied = 0;
    let mut skip_to = 0;
    let mut count = 0;
    for (at, token) in shell_tokens(line) {
        // The items of a list already judged, or text already hidden (#1307).
        if at < skip_to {
            continue;
        }
        if matches!(token, ";" | "&" | "|" | "&&" | "||")
            || token.trim_start_matches(['"', '\'', '`']) == "export"
        {
            in_shell = true;
            continue;
        }
        let Some((key, value)) = shell_assignment(token) else {
            in_shell = false;
            continue;
        };
        if !in_shell || is_status_like(key, value) {
            continue;
        }
        let value_at = at + key.len() + 1;
        // A quoted value runs to the end of its shell word; text glued on is still the value.
        let rest = &line[value_at..];
        // A quoted list ends at its `]` when a word boundary follows (#1307).
        let list_end = quoted_list(rest).map(|(end, _)| end).filter(|&end| {
            rest[end..]
                .chars()
                .next()
                .is_none_or(|c| c.is_whitespace() || matches!(c, ';' | '&' | '|'))
        });
        let judged = match (list_end, quoted_value(rest)) {
            (Some(end), _) => &rest[..end],
            (None, Some((_, inner, _))) if value.starts_with(['"', '\'']) => {
                let closed = (inner.len() + 2).min(rest.len());
                let glued = rest[closed..]
                    .find(|c: char| c.is_whitespace() || matches!(c, ';' | '&' | '|' | '`'))
                    .unwrap_or(rest.len() - closed);
                &rest[..closed + glued]
            }
            _ => value,
        };
        if redact_assignment(key, judged).is_some() {
            // The text after a quoted value stays only when its end is certain (#1117,
            // #1126). An unquoted word ends at whitespace or an operator, unless a quote or
            // a backslash could carry it on, or another assignment follows that this pass
            // would not judge (#1261, review of #1264); then it is hidden to the end.
            // A list followed by a new command is cut at its `]`, and the scan goes on
            // with that command (#1307).
            let next_command = |end: usize| rest[end..].trim_start().starts_with([';', '&', '|']);
            let cut = if let Some(end) = list_end {
                if !rest[end..].contains('=') || next_command(end) {
                    end
                } else {
                    rest.len()
                }
            } else if value.starts_with(['"', '\'']) {
                quoted_end(rest).unwrap_or(rest.len())
            } else if value.contains(['"', '\'', '`', '\\']) || rest[value.len()..].contains('=') {
                rest.len()
            } else {
                value.len()
            };
            let hidden =
                redact_assignment(key, &rest[..cut]).unwrap_or_else(|| "[REDACTED]".to_string());
            out.push_str(&line[copied..value_at]);
            out.push_str(&hidden);
            copied = value_at + cut;
            skip_to = copied;
            count += 1;
            // Only a list cut before a new command lets the scan go on; any other cut
            // keeps what follows as written.
            if list_end != Some(cut) || cut == rest.len() {
                break;
            }
        } else if let Some(end) = list_end {
            // A delivered list is one word: its items must not end the command, or an
            // assignment after it goes unjudged (#1320 review).
            skip_to = value_at + end;
        }
    }
    if count == 0 {
        return None;
    }
    out.push_str(&line[copied..]);
    Some((out, count))
}

/// Where a quoted value provably ends: an unescaped closing quote, nothing glued
/// on, then whitespace or an operator.
/// `None` when the tail could still hold the value or another assignment (#1126).
fn quoted_end(rest: &str) -> Option<usize> {
    let (_, inner, after) = quoted_value(rest)?;
    let end = inner.len() + 2;
    let closed = end <= rest.len() && !inner.ends_with('\\');
    // No backtick: telling one that closes an outer quote from one that opens a
    // substitution holding the value takes a shell parser (#1128).
    let boundary = after
        .chars()
        .next()
        .is_none_or(|c| c.is_whitespace() || matches!(c, ';' | '&' | '|'));
    (closed && boundary && !after.contains('=')).then_some(end)
}

/// Words with byte offsets, with `;`, `&`, `|` and their doubles as their own tokens.
#[allow(clippy::string_slice)]
fn shell_tokens(line: &str) -> Vec<(usize, &str)> {
    let mut out = Vec::new();
    let mut start = None;
    let mut chars = line.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        if c.is_whitespace() || matches!(c, ';' | '&' | '|') {
            if let Some(s) = start.take() {
                out.push((s, &line[s..i]));
            }
            if matches!(c, ';' | '&' | '|') {
                let doubled = c != ';' && chars.next_if(|&(_, n)| n == c).is_some();
                let end = if doubled { i + 2 } else { i + 1 };
                out.push((i, &line[i..end]));
            }
        } else if start.is_none() {
            start = Some(i);
        }
    }
    if let Some(s) = start {
        out.push((s, &line[s..]));
    }
    out
}

/// A credential behind an ordinary assignment on a line the word rule cannot
/// split, hidden from its `=` to the end (review of #865). The line must open
/// with an assignment (not a log line), and the word alone must read as a
/// credential first, or `pass=3` stops being a count (#559).
#[allow(clippy::string_slice)]
fn redact_later_credential(line: &str) -> Option<(String, u32)> {
    let first = line.split_whitespace().find(|w| *w != "export")?;
    shell_assignment(first)?;

    let mut offset = 0;
    let mut first = true;
    for piece in line.split_inclusive(char::is_whitespace) {
        let assignment = shell_assignment(piece.trim_end());
        let later = !first;
        first &= assignment.is_none();
        if let Some((key, value)) = assignment
            && !(later && is_status_like(key, value))
            && redact_assignment(key, value).is_some()
        {
            let lead = piece.len() - piece.trim_start().len();
            let value_at = offset + lead + key.len() + 1;
            let hidden = redact_assignment(key, &line[value_at..])
                .unwrap_or_else(|| "[REDACTED]".to_string());
            return Some((format!("{}{hidden}", &line[..value_at]), 1));
        }
        offset += piece.len();
    }
    None
}

/// One assignment per line: everything after the first `=` is the value, as
/// `env` and `printenv` print it. `find('=')` is a char boundary (#619).
#[allow(clippy::string_slice)]
fn redact_whole_value(line: &str) -> Option<(String, u32)> {
    let eq = line.find('=')?;
    let replacement = redact_assignment(&line[..eq], &line[eq + 1..])?;
    Some((format!("{}={replacement}", &line[..eq]), 1))
}

/// A shell line opening with `NAME=value` words, redacted one word at a time so
/// the command survives (#851). The outer `None` hands the line to the
/// whole-value rule, and in doubt it is not a shell line: a quote or escaped
/// space anywhere, or a single assignment without a closing operator
/// (`PASSWORD=correct /horse`, review of #865).
fn redact_shell_words(line: &str) -> Option<Option<(String, u32)>> {
    if line.contains(['"', '\'', '`']) || line.contains("\\ ") || line.contains("\\\t") {
        return None;
    }

    let mut words = line.split_whitespace().peekable();
    if words.peek() == Some(&"export") {
        words.next();
    }
    let mut assignments = 0;
    while words.peek().is_some_and(|w| shell_assignment(w).is_some()) {
        words.next();
        assignments += 1;
    }
    let closed = matches!(
        line.split_whitespace().next_back(),
        Some("\\" | "&" | "&&" | ";" | "|" | "||")
    );
    let shell_line = match (assignments, words.next()) {
        (0, _) | (1, None) => false,
        (1, Some(_)) => closed,
        _ => true,
    };
    if !shell_line {
        return None;
    }

    // Rebuilt piece by piece, so spacing survives.
    let mut out = String::with_capacity(line.len());
    let mut redacted = 0u32;
    let mut first = true;
    for piece in line.split_inclusive(char::is_whitespace) {
        let word = piece.trim_end();
        let found =
            shell_assignment(word).filter(|(key, value)| first || !is_status_like(key, value));
        first &= shell_assignment(word).is_none();
        match found.and_then(|(key, value)| Some((key, redact_assignment(key, value)?))) {
            Some((key, replacement)) => {
                redacted += 1;
                out.push_str(key);
                out.push('=');
                out.push_str(&replacement);
                out.push_str(piece.strip_prefix(word).unwrap_or(""));
            }
            None => out.push_str(piece),
        }
    }
    Some((redacted > 0).then_some((out, redacted)))
}

/// A status code under the bare key `auth`, as in `front=200 auth=302`: the only
/// lines the newer rules changed in 3,756 traces. Not any short number, or
/// `APP_TOKEN=123` passes (review of #865).
fn is_status_like(key: &str, value: &str) -> bool {
    key.eq_ignore_ascii_case("auth")
        && (1..=3).contains(&value.len())
        && value.bytes().all(|b| b.is_ascii_digit())
}

fn shell_assignment(word: &str) -> Option<(&str, &str)> {
    let (key, value) = word.split_once('=')?;
    let named = key.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    named.then_some((key, value))
}

/// Credentials carrying their issuer's prefix, at the issuer's length, with no
/// name beside them (#862). The length floor is the rule: shorter matches were
/// fixtures.
static BARE_TOKEN: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    regex::Regex::new(concat!(
        r"sk-ant-[A-Za-z0-9_\-]{32,}",
        r"|\bgh[pousr]_[A-Za-z0-9]{36,}",
        r"|\bgithub_pat_[A-Za-z0-9_]{36,}",
        r"|\bAKIA[0-9A-Z]{16}\b",
        r"|\bxox[bpas]-[A-Za-z0-9\-]{20,}",
        // npm, OpenAI project, Stripe live and Google API keys (#1121, #1112).
        r"|\bnpm_[A-Za-z0-9]{36}\b",
        r"|\bsk-(?:proj|svcacct|admin)-[A-Za-z0-9_\-]{32,}",
        r"|\b[rs]k_live_[A-Za-z0-9]{24,}",
        r"|\bAIza[0-9A-Za-z_\-]{35}",
        r"|\beyJ[A-Za-z0-9_\-]{8,}\.eyJ[A-Za-z0-9_\-]{8,}\.[A-Za-z0-9_\-]+",
        // An age identity, such as the vault's file identity, by any tool (#1094).
        r"|\bAGE-SECRET-KEY-1[02-9AC-HJ-NP-Z]{58}\b",
    ))
    .expect("a literal pattern")
});

/// `Authorization: Bearer <token>`. The scheme is kept, so the header still reads.
static BEARER: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    regex::Regex::new(r"(?i)(\bbearer\s+)[A-Za-z0-9._~+/=\-]{16,}").expect("a literal pattern")
});

/// `scheme://user:password@host`. Only the password goes. A `$` or `{` is a
/// placeholder rather than a value.
static URL_PASSWORD: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    regex::Regex::new(r"([a-zA-Z][a-zA-Z0-9+.\-]*://[^\s:/@]+:)[^\s/@${}<]+(@)")
        .expect("a literal pattern")
});

/// `"password": "x"` and `password: x`, in JSON or YAML. The quote and the key stay,
/// so a document still parses.
static KEY_VALUE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    regex::Regex::new(concat!(
        r#"(?i)((?:^|[\s{,"'])(?:[a-z0-9_\-]*(?:password|passwd|client_secret|api_?key|access_?token|auth_?token|secret_?key|private_?key))["']?\s*:\s*)"#,
        r#"("(?:[^"\\]|\\.)+"|'[^']+'|[^\s"',}]+)"#,
    ))
    .expect("a literal pattern")
});

fn is_base64_line(line: &str) -> bool {
    line.trim()
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '=' | '-' | '_'))
}

/// Whether a value after a secret's key is one. A type name or an expression is
/// not. An unquoted value needs a digit and has to be the whole of a YAML-shaped
/// line, since `private_key: Ed25519Key,` in source code is a type.
fn is_a_secret_value(value: &str, whole_line: bool) -> bool {
    let quoted = value.starts_with(['"', '\'']);
    let bare = value.trim_matches(['"', '\'']);
    let lower = bare.to_ascii_lowercase();
    if bare.len() < 4
        || bare.contains(['$', '(', '{', '<', '*'])
        || bare.contains("REDACTED")
        || matches!(
            lower.as_str(),
            "string"
                | "str"
                | "null"
                | "none"
                | "true"
                | "false"
                | "password"
                | "secret"
                | "required"
                | "optional"
        )
    {
        return false;
    }
    if quoted && is_quoted_prose(bare) {
        return false;
    }
    // A short quoted word is usually a field name, as replay over the corpus showed.
    if quoted {
        return bare.len() >= 8 || bare.chars().any(|c| c.is_ascii_digit());
    }
    let camel_case = bare.starts_with(|c: char| c.is_ascii_uppercase())
        && bare.chars().any(|c| c.is_ascii_lowercase());
    whole_line && !camel_case && bare.chars().any(|c| c.is_ascii_digit())
}

/// A URL password that docs and fixtures use as a stand-in, so hiding it only hides the example (#1210).
fn is_placeholder_password(pw: &str) -> bool {
    let lower = pw.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "pass" | "password" | "passwd" | "example" | "changeme" | "placeholder"
    ) || (pw.len() >= MIN_PLACEHOLDER_RUN && lower.chars().all(|c| c == 'x' || c == '*'))
        || is_a_variable_reference(pw)
}

/// `$NAME`, `${NAME}` or Kubernetes' `$(NAME)`, and nothing else: it names where the
/// password comes from, so a manifest still shows it holds no literal (#1261).
fn is_a_variable_reference(text: &str) -> bool {
    let Some(rest) = text.strip_prefix('$') else {
        return false;
    };
    let name = rest
        .strip_prefix('{')
        .and_then(|r| r.strip_suffix('}'))
        .or_else(|| rest.strip_prefix('(').and_then(|r| r.strip_suffix(')')))
        .unwrap_or(rest);
    name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// The structured shapes above, in one line, with how many were hidden.
fn redact_structured(line: &str) -> Option<(String, u32)> {
    let mut count = 0u32;
    let text = BEARER.replace_all(line, |c: &regex::Captures| {
        count += 1;
        format!("{}[REDACTED]", &c[1])
    });
    let text = URL_PASSWORD.replace_all(&text, |c: &regex::Captures| {
        let (Some(head), Some(at)) = (c.get(1), c.get(2)) else {
            return c[0].to_string();
        };
        if is_placeholder_password(text.get(head.end()..at.start()).unwrap_or_default()) {
            return c[0].to_string();
        }
        count += 1;
        format!("{}[REDACTED]{}", &c[1], &c[2])
    });
    let whole = text.clone();
    let text = KEY_VALUE.replace_all(&whole, |c: &regex::Captures| {
        let found = c.get(0).map_or(0..0, |m| m.range());
        let (before, rest) = whole.split_at(found.start);
        let (_, after) = rest.split_at(found.len());
        if !is_a_secret_value(&c[2], before.trim().is_empty() && after.trim().is_empty()) {
            return c[0].to_string();
        }
        count += 1;
        let quote = if c[2].starts_with('"') { "\"" } else { "" };
        format!("{}{quote}[REDACTED]{quote}", &c[1])
    });
    (count > 0).then(|| (text.into_owned(), count))
}

/// Each line with its replacement when it held a credential, and the total hidden.
fn redact_each_line(input: &str) -> (Vec<Option<String>>, u32) {
    let mut redacted = 0u32;
    // One scan decides whether any line is looked at twice.
    let holds_a_token = BARE_TOKEN.is_match(input);
    let mut in_private_key = false;

    let lines = input
        .lines()
        .map(|line| {
            let trimmed = line.trim_end();
            // A key spans lines, so no one line of it matches a pattern. A header inside a
            // string is source code, and a block ends at the first line that is not base64,
            // or an unclosed one would blank the rest of the output.
            if in_private_key {
                if trimmed.trim().starts_with("-----END") {
                    in_private_key = false;
                    return Some(String::new());
                }
                // An encrypted key's own headers come before its body.
                let meta = trimmed.starts_with("Proc-Type:") || trimmed.starts_with("DEK-Info:");
                if meta || is_base64_line(trimmed) {
                    return Some(String::new());
                }
                in_private_key = false;
            }
            let header = trimmed.trim();
            if header.starts_with("-----BEGIN ") && header.ends_with("PRIVATE KEY-----") {
                in_private_key = true;
                redacted += 1;
                // Keeps its indent, or a YAML block scalar stops parsing (review of #1028).
                let indent = trimmed.strip_suffix(header).unwrap_or("");
                return Some(format!("{indent}[REDACTED]"));
            }
            // A color escape glued to the key hid it from the key check (#1038). The line
            // is redacted as written first, so a whole value stays whole (#1040 review:
            // `DB_PASSWORD=x \x1b[32mB=y`); escapes left after that are stripped and the
            // line checked again, so a plain credential beside a colored one cannot end
            // the search. A line loses its color only when that second pass finds one.
            let first = redact_line(trimmed);
            let after = first.as_ref().map_or(trimmed, |(t, _)| t.as_str());
            let assigned = if after.contains('\x1b') {
                let clean = crate::pipeline::collapse::strip_ansi(after);
                match redact_line(&clean) {
                    Some((text, n)) => Some((text, n.max(first.as_ref().map_or(0, |f| f.1)))),
                    None => first,
                }
            } else {
                first
            };
            let (text, count) = assigned
                .as_ref()
                .map_or((trimmed, 0), |(rewritten, count)| {
                    (rewritten.as_str(), *count)
                });
            redacted += count;
            let structured = redact_structured(text);
            let (text, count) = structured
                .as_ref()
                .map_or((text, count), |(rewritten, more)| {
                    redacted += more;
                    (rewritten.as_str(), count + more)
                });
            let tokens = if holds_a_token {
                BARE_TOKEN.find_iter(text).count()
            } else {
                0
            };
            redacted += tokens as u32;
            match (tokens, count) {
                (0, 0) => None,
                (0, _) => Some(text.to_string()),
                _ => Some(BARE_TOKEN.replace_all(text, "[REDACTED]").into_owned()),
            }
        })
        .collect();
    (lines, redacted)
}

/// The same redaction for a payload a reader takes as a document: no marker
/// line on top, and every line it did not change handed back byte for byte,
/// line ending included. The caller says what was hidden somewhere else (#866).
pub fn redact_in_place(input: &str) -> Option<(String, u32)> {
    let (lines, redacted) = redact_each_line(input);
    if redacted == 0 {
        return None;
    }
    let mut out = String::with_capacity(input.len());
    for (piece, replaced) in input.split_inclusive('\n').zip(lines) {
        match replaced {
            Some(text) => {
                let body = piece.trim_end_matches(['\n', '\r']);
                out.push_str(&text);
                out.push_str(piece.strip_prefix(body).unwrap_or(""));
            }
            None => out.push_str(piece),
        }
    }
    Some((out, redacted))
}

/// `input` with every credential hidden in place, or `input` itself: for text kept
/// in the store, which must never hold what the model was not shown (#1003).
pub fn scrub(input: &str) -> std::borrow::Cow<'_, str> {
    redact_in_place(input).map_or(std::borrow::Cow::Borrowed(input), |(t, _)| t.into())
}

/// The payload with every sensitive assignment's value replaced, or `None` when
/// there was nothing to hide. Keyed on the payload, not the command: none of the
/// env-shaped traces with a credential came from `env` (#344).
pub fn redact_sensitive_assignments(input: &str) -> Option<String> {
    let mut out = String::with_capacity(input.len());
    let (lines, redacted) = redact_each_line(input);
    for (line, replaced) in input.lines().zip(lines) {
        out.push_str(replaced.as_deref().unwrap_or(line.trim_end()));
        out.push('\n');
    }
    // A marker line, as `distill_env_output` has: anything cut is announced.
    (redacted > 0).then(|| format!("[CONTEXERE: {redacted} sensitive value(s) redacted]\n{out}"))
}

/// The variables the GitHub Actions runner sets on every job: paths, refs and ids,
/// none of them a secret. `GITHUB_` stays a prefix pattern for anything else, such
/// as `GITHUB_PAT`; hiding these hid the command a workflow script ran (#1281).
const GITHUB_RUNNER_VARS: &[&str] = &[
    "GITHUB_ACTION",
    "GITHUB_ACTION_PATH",
    "GITHUB_ACTION_REPOSITORY",
    "GITHUB_ACTIONS",
    "GITHUB_ACTOR",
    "GITHUB_ACTOR_ID",
    "GITHUB_API_URL",
    "GITHUB_BASE_REF",
    "GITHUB_ENV",
    "GITHUB_EVENT_NAME",
    "GITHUB_EVENT_PATH",
    "GITHUB_GRAPHQL_URL",
    "GITHUB_HEAD_REF",
    "GITHUB_JOB",
    "GITHUB_OUTPUT",
    "GITHUB_PATH",
    "GITHUB_REF",
    "GITHUB_REF_NAME",
    "GITHUB_REF_PROTECTED",
    "GITHUB_REF_TYPE",
    "GITHUB_REPOSITORY",
    "GITHUB_REPOSITORY_ID",
    "GITHUB_REPOSITORY_OWNER",
    "GITHUB_REPOSITORY_OWNER_ID",
    "GITHUB_RETENTION_DAYS",
    "GITHUB_RUN_ATTEMPT",
    "GITHUB_RUN_ID",
    "GITHUB_RUN_NUMBER",
    "GITHUB_SERVER_URL",
    "GITHUB_SHA",
    "GITHUB_STATE",
    "GITHUB_STEP_SUMMARY",
    "GITHUB_TRIGGERING_ACTOR",
    "GITHUB_WORKFLOW",
    "GITHUB_WORKFLOW_REF",
    "GITHUB_WORKFLOW_SHA",
    "GITHUB_WORKSPACE",
];

/// A key whose value must never be delivered, trimmed of indent and `export`.
/// Per underscore segment, not substring: `PASSED`, `AUTHORS` and `MONKEYS`
/// once lost their values (#408). A pattern ending in `_` is a prefix of the
/// first segment, one with `_` spans segments, anything else matches a segment
/// or its tail (`MYPASSWORD`). `BYPASS` is a known false positive, the safe
/// direction. `ASKPASS` is not one: `SSH_ASKPASS` names a helper program and
/// `SSH_ASKPASS_REQUIRE` a mode, and hiding them hid a whole command (#1136).
pub(crate) fn is_sensitive_key(key: &str) -> bool {
    let k = key.trim().trim_start_matches("export ").trim();
    if k.is_empty() || !k.chars().all(|c| c.is_alphanumeric() || c == '_') {
        return false;
    }
    let upper = k.to_uppercase();
    if GITHUB_RUNNER_VARS.contains(&upper.as_str()) {
        return false;
    }
    let segments: Vec<&str> = upper.split('_').filter(|s| !s.is_empty()).collect();
    let Some(first) = segments.first() else {
        return false;
    };
    // `auth_type=rerequest`, `token_type=bearer`: a key ending in TYPE names a kind (#1321).
    if segments.len() > 1 && segments.last() == Some(&"TYPE") {
        return false;
    }

    SENSITIVE_PATTERNS
        .iter()
        .any(|p| match p.strip_suffix('_') {
            Some(prefix) => *first == prefix,
            None if p.contains('_') => {
                let want: Vec<&str> = p.split('_').collect();
                segments.windows(want.len()).any(|w| w == want.as_slice())
            }
            None => segments
                .iter()
                .any(|s| (s == p || s.ends_with(p)) && *s != "ASKPASS"),
        })
}

/// Slices here are proven to sit on a char boundary rather than assumed to.
/// A file-level allow used to cover them and hid a real panic elsewhere (#619),
/// so the exemption is per function and says why.
///
/// `find('=')` returns a boundary and `+1` steps past one ASCII byte.
/// `env` output, redacted rather than summarised: every line is the answer, and
/// a per-prefix count once dropped eight values and printed the password (#342).
#[allow(clippy::string_slice)]
pub fn distill_env_output(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut redacted_count = 0u32;
    let mut parsed_any = false;

    for line in input.lines() {
        let trimmed = line.trim_end();
        if !trimmed.contains('=') {
            // Not ours to reshape.
            out.push_str(trimmed);
            out.push('\n');
            continue;
        }
        parsed_any = true;
        // The shared predicate (#408, #486), whole-value form: an env line is one assignment.
        if let Some((rewritten, count)) = redact_whole_value(trimmed) {
            redacted_count += count;
            out.push_str(&rewritten);
            out.push('\n');
        } else {
            out.push_str(trimmed);
            out.push('\n');
        }
    }

    // No `KEY=VALUE` line: not env output (#143).
    if !parsed_any {
        return input.to_string();
    }

    // A marker only when something was hidden, so `[REDACTED]` is known to be OMNI's.
    if redacted_count > 0 {
        return format!("[CONTEXERE: {redacted_count} sensitive value(s) redacted]\n{out}");
    }
    out
}

fn distill_fallback(segments: &[OutputSegment]) -> String {
    let mut out = String::new();
    let mut line_count = 0;

    for seg in segments {
        if matches!(seg.tier, SignalTier::Critical | SignalTier::Important) {
            for line in seg.content.lines() {
                if line_count >= 30 {
                    break;
                }
                out.push_str(line);
                out.push('\n');
                line_count += 1;
            }
        }
        if line_count >= 30 {
            break;
        }
    }

    if out.trim().is_empty() {
        for seg in segments {
            for line in seg.content.lines() {
                if line_count >= 30 {
                    break;
                }
                out.push_str(line);
                out.push('\n');
                line_count += 1;
            }
            if line_count >= 30 {
                break;
            }
        }
    }

    out.trim().to_string()
}

#[cfg(test)]
mod tests {
    /// Both values name something, neither holds a secret (#1262).
    #[test]
    fn keeps_a_bare_endpoint_and_a_variable_name() {
        let out = redact_sensitive_assignments(
            "API = \"https://api.example.com\"\nTOKEN_ENV = \"EXAMPLE_TOKEN\"\n",
        );
        assert!(out.is_none(), "{out:?}");
        // A webhook's path, a query and a base32 value under a plain key stay hidden.
        for line in [
            "API = \"https://hooks.example.com/services/T0AB/B0CD/Xyz9Abc\"",
            "API = \"https://api.example.com/v1?key=abc\"",
            "API = \"https://api.example.com/hooks/a1b2c3d4e5f6a7b8c9d0\"",
            "TOKEN = \"JBSWY3DP_EHPK3PXP\"",
        ] {
            assert!(redact_sensitive_assignments(line).is_some(), "{line}");
        }
    }

    /// A URL whose password is a reference holds no literal, and a masked unquoted
    /// value ends with its shell word (#1261).
    #[test]
    fn a_referenced_url_password_is_kept_and_a_mask_ends_with_its_word() {
        let pw = concat!("DB_PASS", "WORD");
        for reference in [format!("${pw}"), format!("${{{pw}}}"), format!("$({pw})")] {
            let line = format!(
                "run `bash -c \"export DATABASE_URL=postgresql://u:{reference}@db/app && npm start\"`, which"
            );
            assert!(redact_in_place(&line).is_none(), "{line}");
        }
        let line = "run `bash -c \"export API_TOKEN=opaque-literal-1261 && npm start\"`, which";
        let (out, _) = redact_in_place(line).expect("hidden");
        assert!(!out.contains("opaque-literal"), "{out}");
        assert!(out.contains("&& npm start"), "{out}");
        // A second assignment after it is not judged here, so it is hidden too.
        let two = "run `bash -c \"export API_TOKEN=opaque-one DB_SECRET=opaque-two && npm start\"`";
        let (out, _) = redact_in_place(two).expect("hidden");
        assert!(!out.contains("opaque-two"), "{out}");
    }

    /// Shapes that reached the model with the secret in them (GHSA-4fjc-frjg-fj9v).
    #[test]
    fn hides_keys_tokens_and_passwords_in_their_usual_shapes() {
        let secret = "canary9not9real9value";
        for input in [
            format!(
                "-----BEGIN RSA PRIVATE KEY-----\n{secret}\n{secret}\n-----END RSA PRIVATE KEY-----\nafter\n"
            ),
            format!("Authorization: Bearer {secret}\n"),
            format!("postgres://admin:{secret}@db.invalid/app\n"),
            format!("{{\"password\":\"{secret}\"}}\n"),
            format!("{{\"client_secret\": \"{secret}\", \"a\": 1}}\n"),
            format!("password: {secret}\n"),
            format!("db_password: '{secret}'\n"),
            "token eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0In0.c2lnbmF0dXJl canary9not9real9value\n"
                .replace(" canary9not9real9value", ""),
        ] {
            let (out, count) = super::redact_in_place(&input).expect("redacted");
            assert!(!out.contains(secret) && !out.contains("eyJzdWIi"), "{out}");
            assert!(count > 0);
            assert!(out.ends_with('\n'), "{out:?}");
        }
    }

    #[test]
    fn a_redacted_json_document_still_parses() {
        let (out, _) = super::redact_in_place("{\"password\": \"canary9\", \"n\": 1}\n").unwrap();
        let v: serde_json::Value = serde_json::from_str(&out).expect("still JSON");
        assert_eq!(v["n"], 1);
    }

    #[test]
    fn a_private_key_block_ends_where_it_ends() {
        let (out, _) = super::redact_in_place(
            "-----BEGIN PRIVATE KEY-----\nabc\n-----END PRIVATE KEY-----\nkeep me\n",
        )
        .unwrap();
        assert!(out.contains("keep me"), "{out}");
    }

    /// An unclosed block must not take the rest of the output with it.
    #[test]
    fn an_unclosed_key_block_stops_at_the_first_line_that_is_not_base64() {
        let (out, _) = super::redact_in_place(
            "-----BEGIN PRIVATE KEY-----\nabc+/=\nfn after() {}\nmore text\n",
        )
        .unwrap();
        assert!(!out.contains("abc+/="), "{out}");
        assert!(
            out.contains("fn after() {}") && out.contains("more text"),
            "{out}"
        );
    }

    #[test]
    fn hides_an_encrypted_key_and_a_value_with_an_escaped_quote() {
        let (out, _) = super::redact_in_place(
            "-----BEGIN RSA PRIVATE KEY-----\nProc-Type: 4,ENCRYPTED\nDEK-Info: AES-128-CBC,AB12\n\nabc+/=\n-----END RSA PRIVATE KEY-----\nkeep\n",
        )
        .unwrap();
        assert!(!out.contains("abc+/=") && !out.contains("AES-128"), "{out}");
        assert!(out.contains("keep"), "{out}");

        let doc = r#"{"password":"canary9\"tail-of-it"}"#;
        let (out, _) = super::redact_in_place(&format!("{doc}\n")).unwrap();
        assert!(!out.contains("tail-of-it"), "{out}");
        let v: serde_json::Value = serde_json::from_str(&out).expect("still JSON");
        assert_eq!(v["password"], "[REDACTED]");
    }

    #[test]
    fn a_quoted_secret_may_hold_spaces() {
        let (out, _) =
            super::redact_in_place("{\"password\":\"correct horse 9 battery\"}\n").unwrap();
        assert!(!out.contains("horse"), "{out}");
        let v: serde_json::Value = serde_json::from_str(&out).expect("still JSON");
        assert_eq!(v["password"], "[REDACTED]");
    }

    /// Words beside a secret's name that hold no secret.
    #[test]
    fn leaves_placeholders_types_and_prose_alone() {
        for input in [
            "const H: &str = \"-----BEGIN PRIVATE KEY-----\";\nfn alpha() {}\nfn beta() {}\n",
            "    private_key: Ed25519PrivateKey,\n",
            "  apiKey: Base64String;\n",
            "password: Argon2Hash\n",
            "password: string\n",
            "password: required\n",
            "\"api_key\": \"apikey\"\n",
            "\"password\": null\n",
            "password: ${DB_PASSWORD}\n",
            "\"api_key\": \"$API_KEY\"\n",
            "password: getpass()\n",
            "postgres://user:${PASS}@host/db\n",
            "https://example.com:8080/path\n",
            "the bearer of this note\n",
            "-----BEGIN CERTIFICATE-----\nabc\n-----END CERTIFICATE-----\n",
            "fn check(password: &str) -> bool\n",
        ] {
            assert_eq!(super::redact_in_place(input), None, "{input}");
        }
    }

    /// A shell line keeps its command after a redacted value (#851).
    #[test]
    fn a_shell_line_keeps_the_command_after_a_redacted_value() {
        let input = "run: |\n  APP_ROOT=/tmp/x APP_LISTEN=tcp:127.0.0.1:7777 \\\n    APP_TOKEN=demo-token ./bin/app serve &\n  APP_TOKEN=demo-token APP_BACKEND=container \\\n    ./bin/app serve &\n  echo done\n";
        let out = redact_sensitive_assignments(input).expect("two tokens are redacted");
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(
            lines,
            [
                "[CONTEXERE: 2 sensitive value(s) redacted]",
                "run: |",
                "  APP_ROOT=/tmp/x APP_LISTEN=tcp:127.0.0.1:7777 \\",
                "    APP_TOKEN=[REDACTED] ./bin/app serve &",
                "  APP_TOKEN=[REDACTED] APP_BACKEND=container \\",
                "    ./bin/app serve &",
                "  echo done",
            ]
        );
    }

    /// A credential behind an ordinary assignment is hidden.
    #[test]
    fn a_later_assignment_on_a_shell_line_is_redacted_too() {
        let out = redact_sensitive_assignments("APP_ROOT=/tmp/x APP_TOKEN=demo-token ./bin/app\n")
            .expect("the second assignment holds a credential");
        assert!(!out.contains("demo-token"), "{out}");
        assert!(
            out.contains("APP_ROOT=/tmp/x APP_TOKEN=[REDACTED] ./bin/app"),
            "{out}"
        );
    }

    #[test]
    fn env_output_is_never_split_into_words() {
        let out = distill_env_output("HOME=/root\nDB_PASSWORD=correct B=horse &\n");
        assert!(out.contains("DB_PASSWORD=[REDACTED]"), "{out}");
        assert!(!out.contains("horse"), "{out}");
    }

    /// A credential behind an assignment on an unsplittable line is hidden (review of #865).
    #[test]
    fn a_later_credential_is_hidden_on_a_line_that_cannot_be_split() {
        for line in [
            "APP_ROOT=/tmp APP_TOKEN=abc12345 ./app a\\ b &",
            "APP_ROOT=/tmp APP_TOKEN=\"abc12345 def\" ./app",
        ] {
            let out = redact_sensitive_assignments(line).expect("the token is a credential");
            assert!(!out.contains("abc12345"), "{line} came back as {out}");
            assert!(out.contains("APP_ROOT=/tmp APP_TOKEN="), "{out}");
        }
        assert_eq!(
            redact_sensitive_assignments("name=\"x y\" pass=3 fail=0"),
            None
        );
        assert_eq!(
            redact_sensitive_assignments("INFO done token=abc12345 user=bob"),
            None
        );
    }

    /// Mid-line credentials after `export` or an operator are hidden (#909).
    #[test]
    fn a_credential_assigned_after_a_shell_operator_is_hidden() {
        for (line, kept) in [
            (
                "* * * * * cd /home/app && export DATABASE_PASSWORD=\"h3fake12345\" && export RAILS_ENV=production",
                "* * * * * cd /home/app && export DATABASE_PASSWORD=\"",
            ),
            (
                "cd /srv; API_TOKEN=h3fake12345 ./run",
                "cd /srv; API_TOKEN=",
            ),
            (
                "bash -c 'export DB_PASSWORD=h3fake12345; ./x'",
                "bash -c 'export DB_PASSWORD=",
            ),
            // Review of #913: glued operator, ordinary assignment first, quoted value opening with
            // a space.
            ("cd /app;DB_PASSWORD=h3fake12345", "cd /app;DB_PASSWORD="),
            (
                "cd /app && export RAILS_ENV=production DB_PASSWORD=h3fake12345",
                "export RAILS_ENV=production DB_PASSWORD=",
            ),
            (
                "cd /app && export DB_PASSWORD=\" h3fake12345\"",
                "cd /app && export DB_PASSWORD=\"",
            ),
            (
                "cd /app && export DB_PASSWORD=\"\"h3fake12345",
                "cd /app && export DB_PASSWORD=",
            ),
        ] {
            let out = redact_sensitive_assignments(line).expect("a credential");
            assert!(!out.contains("h3fake12345"), "{line} came back as {out}");
            assert!(out.contains(kept), "{out}");
        }
        // #1117: a quoted value ends at its shell word, so the command after it stays.
        let out =
            redact_sensitive_assignments("b: export DATABASE_PASSWORD=\"h3fake12345\"; tail two")
                .expect("a credential");
        assert!(
            out.lines()
                .any(|l| l == "b: export DATABASE_PASSWORD=\"[REDACTED]\"; tail two"),
            "{out}"
        );
        // #1126: when the end of the value is not certain, the tail is hidden with it.
        for line in [
            "cd /app && export DB_PASSWORD=\"h3fake1\" API_TOKEN=h3fake12345",
            "cd /app && export DB_PASSWORD=\"h3fake1\\\" h3fake12345\"; tail",
            "cd /app && export DB_PASSWORD=\"h3fake1\"`printf h3fake12345`",
            "cd /app && export DB_PASSWORD=\"h3fake1\"\" h3fake12345\"; tail",
            // #1128: a backtick after the value may open a substitution that holds it, and a
            // leading backtick still counts as export.
            "cd /app && export DB_PASSWORD=\"h3fake1\"` printf h3fake12345`",
            "echo \\` && export DB_PASSWORD=\"h3fake1\"`printf h3fake12345`",
            "c: `export DATABASE_PASSWORD=\"h3fake12345\"` tail three",
        ] {
            let out = redact_sensitive_assignments(line).expect("a credential");
            assert!(!out.contains("h3fake1"), "{line} came back as {out}");
        }
        // No shell context: a log line is still delivered.
        assert_eq!(
            redact_sensitive_assignments("INFO cron ok token=abc12345 user=bob"),
            None
        );
        // Review of #913: a harmless quoted value is judged without the command after it.
        assert_eq!(
            redact_sensitive_assignments("cd /app && export ssh_key=\"deploy.pub\" && ./run"),
            None
        );
        assert_eq!(
            redact_sensitive_assignments("cd /app && export RAILS_ENV=production"),
            None
        );
    }

    /// A status behind an assignment is delivered; four digits under a credential name are not.
    #[test]
    fn a_status_code_behind_another_assignment_is_delivered() {
        assert_eq!(redact_sensitive_assignments("front=200 auth=302"), None);
        assert_eq!(
            redact_sensitive_assignments("  name=\"x y\" auth=302 ok"),
            None
        );
        let out = redact_sensitive_assignments("APP_ROOT=/x auth=1234 ./a")
            .expect("four digits is a credential");
        assert!(!out.contains("1234"), "{out}");
        // Review of #865.
        for line in [
            "APP_ROOT=/tmp APP_TOKEN=123 ./app",
            "A=1 DB_AUTH=302 B=2",
            "x=\"a b\" API_KEY=77",
        ] {
            let out =
                redact_sensitive_assignments(line).expect("a credential under a credential's name");
            assert!(out.contains("[REDACTED]"), "{line} came back as {out}");
        }
        assert!(redact_sensitive_assignments("auth=302 front=200").is_some());
    }

    /// A count under a URL key is delivered (#1144).
    #[test]
    fn delivers_a_count_under_a_url_key() {
        for line in [
            "DATABASE_URL=1",
            "CLOUD_DATABASE_URL=0",
            "REDIS_URL=12",
            "MONGO_URL=\"3\"",
        ] {
            assert_eq!(redact_sensitive_assignments(line), None, "{line}");
        }
    }

    /// The #1144 rule is for URL keys only: a numeric password stays hidden.
    #[test]
    fn hides_a_number_under_a_holding_key() {
        assert!(redact_sensitive_assignments("DB_PASSWORD=123456").is_some());
    }

    /// A URL key still hides a URL that carries a password (#1144).
    #[test]
    fn hides_a_url_with_a_password_under_a_url_key() {
        let line = "DATABASE_URL=postgres://app:opaque9value@db/x";
        assert!(redact_sensitive_assignments(line).is_some());
    }

    /// A count or a status under a name that describes a credential is delivered (#1022, #1009).
    #[test]
    fn a_number_under_a_name_that_describes_a_credential_is_delivered() {
        for line in [
            "    token_limit = 100000 if provider in (\"gemini\", \"openai\") else 8000",
            "    token_count = 12",
            "    token_count = 12 # total",
            "    token_limit = 100000 * 2",
            "models_noauth=401",
            "status_noauth=401",
            "TOKEN_TTL=3600",
            "TOKEN_TTL_SECONDS=3600",
            "MAX_TOKEN_COUNT=12",
        ] {
            assert_eq!(redact_sensitive_assignments(line), None, "{line}");
        }
        // The name alone is not enough, and neither is a number under a holding name.
        for line in [
            "token_limit = sk_live_A1b2C3d4E5f6G7h8",
            "token_count = 12abcDEF34ghiJKL",
            "AUTH_CODE=123456",
            "APP_TOKEN=123",
            "DB_AUTH=302",
            // Review of #1028: a password may start with digits.
            "MAX_PASSWORD=\"123 correct horse battery staple\"",
            "MAX_PASSWORD=123 correct horse battery staple",
            "MAX_PASSWORD=\"123 if you ask\"",
            "MAX_PASSWORD=123 456 789",
            "token_limit = 12 # API_TOKEN=canary-abc-123",
            "token_limit = 12 # old value sk_live_A1b2C3d4E5f6G7h8",
            // #1049: a describing word in the middle, a credential at the end.
            "API_TOKEN_TTL_SECRET=99887766",
            "SECRET_COUNT_KEY=482913",
            "AUTH_LIMIT_PIN=4821",
        ] {
            let out = redact_sensitive_assignments(line).expect("a credential");
            assert!(out.contains("[REDACTED]"), "{line} came back as {out}");
        }
    }

    #[test]
    fn delivers_the_names_a_credential_grants() {
        for line in [
            "  token_policies  = [\"github-ci-prod\", \"default\"]",
            "  token_policies  = [\"github-ci-prod\", \"default\"],",
            "token_policies = \"default\"",
            "oauth_scopes = [\"read\", \"write\"]",
            "API_KEY_ROLE=viewer",
        ] {
            assert_eq!(redact_sensitive_assignments(line), None, "{line}");
        }
        // The name alone is not enough: a value with entropy stays hidden.
        for line in [
            "token_policies = [\"sk_live_A1b2C3d4E5f6G7h8\"]",
            "token_policies = \"Xy9-kQ2pLm\"",
            "oauth_scopes = [\"read\", \"ghp_A1b2C3d4E5f6\"]",
            "API_TOKEN_ROLE=s3cr3t:token",
            // Review of #1044: a grant word inside the key, not at its end.
            "VAULT_ROLE_SECRET_ID=8f3a2c52-0e4d-4b6e-9a9f-1234567890ab",
            "SCOPE_TOKEN=abc-def",
        ] {
            let out = redact_sensitive_assignments(line).expect("a credential");
            assert!(out.contains("[REDACTED]"), "{line} came back as {out}");
        }
    }

    /// A scan row under `auth` keeps its labels and the fields after them (#1307).
    #[test]
    fn delivers_auth_labels_in_a_list() {
        for line in [
            "row-a | ctx1 | tags=['v1'] | hosts=1 | auth=['basicAuth'] | waf=[True]",
            "row-b | ctx2 | tags=['v2'] | hosts=3 | auth=['none'] | waf=[False]",
            "row-c | ctx3 | hosts=2 | auth=none | waf=True",
            "row-d | ctx4 | hosts=2 | gate=['basicAuth'] | waf=[True]",
            "row-e | ctx5 | auth=['gw:authz(Deny,3)', 'oidc'] | waf=[True, False]",
            "auth=['none']",
            "oauth_scopes = ['read', \"write\"]",
        ] {
            assert_eq!(redact_sensitive_assignments(line), None, "{line}");
        }
    }

    /// A list that reads as a secret stays hidden, up to its `]` (#1307).
    #[test]
    fn hides_a_list_that_is_not_labels_up_to_its_bracket() {
        for line in [
            "row-f | auth=['hunter2'] | waf=[True]",
            "row-g | auth=['none', 'Xy9kQ2pLm7'] | waf=[True]",
            "row-h | auth=['a b'] | waf=[True]",
            "row-i | api_token=['none'] | waf=[True]",
        ] {
            let out = redact_sensitive_assignments(line).expect("a credential");
            assert!(
                out.contains("=[REDACTED] | waf=[True]"),
                "{line} came back as {out}"
            );
        }
    }

    /// Text that could still belong to a hidden list goes with it (#1307, #1261).
    #[test]
    fn hides_to_the_end_when_a_hidden_list_may_go_on() {
        for (line, gone) in [
            ("x | auth=['hunter2'] app_token=abc123", "abc123"),
            ("x | auth=['hunter2']tail | y=1", "tail"),
        ] {
            let out = redact_sensitive_assignments(line).expect("a credential");
            assert!(!out.contains(gone), "{line} came back as {out}");
        }
    }

    /// An assignment after a delivered list, or after the next `|`, is still judged
    /// (#1320 review).
    #[test]
    fn judges_an_assignment_after_a_list() {
        for line in [
            "x | auth=['none', 'basicAuth'] app_token=abc123",
            "x | auth=['hunter2'] | app_token=abc123 | y=1",
        ] {
            let out = redact_sensitive_assignments(line).expect("a credential");
            assert!(
                out.contains("app_token=[REDACTED]"),
                "{line} came back as {out}"
            );
        }
    }

    /// A long row is walked in one pass, one field at a time (#1320 review).
    #[test]
    fn hides_every_field_of_a_long_row() {
        let row = "x".to_string() + &" | app_token=['a']".repeat(5000);
        let (_, hidden) = redact_in_place(&row).expect("a credential");
        assert_eq!(hidden, 5000);
    }

    #[test]
    fn delivers_a_pinned_provider_package() {
        for line in [
            "anthropic==0.40.0",
            "openai==2.9.0",
            "openai = 2.9.0",
            "openai==1.0.0rc1",
            "gemini = \"0.8.3\"",
            "openai==1.0.0-beta.1",
            "anthropic==0.3.0.post1",
            "openai==1.0.0rc1.dev1",
        ] {
            assert_eq!(redact_sensitive_assignments(line), None, "{line}");
        }
        // Only a version under only a provider name.
        for line in [
            "openai=canary-not-a-version",
            "openai==1",
            "api=123456",
            "OPENAI_API_KEY=1.2.3",
            "openai=1.2.3 canary",
            // Review of #1041: free text after the numbers is not a release tag.
            "api=1.2.Ab3dEf9Gh2Jk4Lm6",
            "openai==1.2.abcdef",
            "openai==1.0.0+local.1",
        ] {
            let out = redact_sensitive_assignments(line).expect("a credential");
            assert!(out.contains("[REDACTED]"), "{line} came back as {out}");
        }
    }

    #[test]
    fn scrub_hides_a_credential_and_borrows_clean_text() {
        assert!(matches!(
            super::scrub("ls -la\n"),
            std::borrow::Cow::Borrowed(_)
        ));
        let out = super::scrub("echo ok\nDB_PASSWORD=canary-xyz-123\n");
        assert!(!out.contains("canary-xyz-123"), "{out}");
        assert!(out.starts_with("echo ok\n"), "{out}");
    }

    /// A bare prefixed token is hidden (#862).
    #[test]
    fn a_bare_provider_token_is_hidden_without_a_name_beside_it() {
        let body = "A1b2C3d4".repeat(12);
        for token in [
            format!("sk-ant-usr-{body}"),
            format!("ghp_{}", "A1b2C3d4e".repeat(4)),
            format!("github_pat_{body}"),
            "AKIAIOSFODNN7EXAMPLE".to_string(),
            format!("xoxb-{}", "A1b2C3d4".repeat(3)),
        ] {
            let line = format!("/home/dev/.keyfile:1: command not found: {token}");
            let out = redact_sensitive_assignments(&line).expect("a credential");
            assert!(!out.contains(&token), "{token} was delivered");
            assert_eq!(
                out,
                "[CONTEXERE: 1 sensitive value(s) redacted]\n/home/dev/.keyfile:1: command not found: [REDACTED]\n"
            );
        }
    }

    /// npm, OpenAI, Stripe and Google keys are hidden, alone or beside a key the
    /// other patterns already knew (#1121), and a Google key on a diff line (#1112).
    #[test]
    fn hides_every_provider_key_in_one_output() {
        let body = "A1b2C3d4e".repeat(4);
        let known = [
            format!("sk-ant-api03-{}", "A1b2C3d4".repeat(5)),
            concat!("AK", "IA", "IOSFODNN7", "EXAMPLE").to_string(),
        ];
        let new = [
            format!("npm_{body}"),
            format!("sk-proj-{}", "A1b2C3d4".repeat(5)),
            format!("sk_live_{}", "A1b2C3d4".repeat(3)),
            format!("AIza{}", body.strip_suffix('e').unwrap_or(&body)),
        ];
        for key in &new {
            for other in known.iter().chain(std::iter::once(key)) {
                let input = format!("a value: {other}\nb value: {key}\n");
                let out = redact_sensitive_assignments(&input).expect("a credential");
                assert!(!out.contains(key.as_str()), "{key} was delivered: {out}");
                assert!(
                    !out.contains(other.as_str()),
                    "{other} was delivered: {out}"
                );
            }
        }
        let google = &new[3];
        for line in [
            format!("-FIREBASE_KEY = {google}"),
            format!(r#"{{"patch":"@@ -49 @@\n-FIREBASE_KEY = {google}\n+FIREBASE_KEY = \n"}}"#),
        ] {
            let out = redact_sensitive_assignments(&line).expect("a credential");
            assert!(!out.contains(google.as_str()), "{out}");
        }
    }

    /// Fixture-sized strings are left alone.
    #[test]
    fn a_prefix_shorter_than_a_real_token_is_left_alone() {
        for line in [
            "see sk-ant-abc123 in the docs",
            "the ghp_ prefix marks a GitHub token",
            "AKIAIOSFODNN7 is three short",
            "xoxb-1234 is not a token",
        ] {
            assert_eq!(redact_sensitive_assignments(line), None, "{line}");
        }
    }

    #[test]
    fn a_token_already_hidden_by_its_assignment_is_counted_once() {
        let line = format!("ANTHROPIC_API_KEY=sk-ant-api03-{}", "A1b2C3d4".repeat(12));
        let out = redact_sensitive_assignments(&line).expect("a credential");
        assert_eq!(
            out,
            "[CONTEXERE: 1 sensitive value(s) redacted]\nANTHROPIC_API_KEY=[REDACTED]\n"
        );
    }

    /// A value with a space is redacted whole: what follows could be a command or the rest of a
    /// passphrase.
    #[test]
    fn a_value_followed_by_a_bare_word_is_still_redacted_whole() {
        for line in [
            "PASSWORD=correct horse battery",
            "API_TOKEN=abc npm start",
            // Review of #865.
            "PASSWORD=correct /horse",
            "API_TOKEN=abc ./run --fast",
        ] {
            let out = redact_sensitive_assignments(line).expect("a credential");
            let body = out.lines().nth(1).expect("the redacted line");
            assert!(body.ends_with("=[REDACTED]"), "{line} came back as {body}");
        }
        // A quoted line is never split into words.
        let out = redact_sensitive_assignments("API_TOKEN=\"a ./b\" &").expect("a credential");
        assert!(!out.contains("./b"), "{out}");
        let out =
            redact_sensitive_assignments("API_TOKEN=abc\\ /suffix ./app &").expect("a credential");
        assert!(!out.contains("/suffix"), "{out}");
    }

    /// Substring matching made `passed=3208` a credential on every output (#408).
    #[test]
    fn leaves_ordinary_words_that_merely_contain_a_pattern() {
        for key in [
            "passed", "elapsed", "bypassed", "authors", "monkeys", "keywords", "credits", "author",
        ] {
            assert!(
                !is_sensitive_key(key),
                "{key} is not a credential and its value must survive"
            );
        }
    }

    /// Every credential key still matches, including undelimited spellings (#408, #342, #344).
    #[test]
    fn still_hides_every_key_that_names_a_credential() {
        for key in [
            "DB_POSTGRESDB_PASSWORD",
            "API_KEY_N8N",
            "SSH_PRIVATE_KEY",
            "AWS_SECRET_ACCESS_KEY",
            "ANTHROPIC_API_KEY",
            "GITHUB_TOKEN",
            "DATABASE_URL",
            "REDIS_URL",
            "CLIENT_SECRET",
            "GOOGLE_CREDENTIALS",
            "MYPASSWORD",
            "APIKEY",
            "export SECRET_VALUE",
        ] {
            assert!(
                is_sensitive_key(key),
                "{key} names a value that must not ship"
            );
        }
    }

    /// A key ending in TYPE names a kind of credential, never the credential (#1321).
    #[test]
    fn leaves_a_key_that_names_a_kind() {
        for key in ["auth_type", "token_type", "KEY_TYPE", "AUTH_TOKEN_TYPE"] {
            assert!(!is_sensitive_key(key), "{key} holds a kind, not a secret");
        }
    }

    /// The OAuth dialog link from #1321 comes back whole.
    #[test]
    fn delivers_auth_type_in_a_login_url() {
        let url =
            "https://example.com/dialog/oauth?client_id=123&response_type=code&auth_type=rerequest";
        assert_eq!(redact_sensitive_assignments(url), None);
    }

    /// Every env value survives except the secret (#342).
    #[test]
    fn keeps_every_value_and_redacts_only_the_secret() {
        let input = "DB_TYPE=postgresdb\n\
                     DB_POSTGRESDB_HOST=db.svc.internal\n\
                     DB_POSTGRESDB_PORT=5432\n\
                     DB_POSTGRESDB_USER=appuser\n\
                     DB_POSTGRESDB_PASSWORD=hunter2\n\
                     APP_HOST=app.example.com\n";
        let out = super::distill_env_output(input);

        for kept in [
            "DB_TYPE=postgresdb",
            "DB_POSTGRESDB_HOST=db.svc.internal",
            "DB_POSTGRESDB_PORT=5432",
            "DB_POSTGRESDB_USER=appuser",
            "APP_HOST=app.example.com",
        ] {
            assert!(out.contains(kept), "value must survive: {kept}\n{out}");
        }
        assert!(
            !out.contains("hunter2"),
            "the secret must not appear:\n{out}"
        );
        assert!(out.contains("DB_POSTGRESDB_PASSWORD=[REDACTED]"), "{out}");
    }

    /// Not env output: nothing to summarise (#143).
    #[test]
    fn returns_input_when_no_key_value_line_is_present() {
        let input = "Warming up\nnothing here looks like an assignment\n";
        assert_eq!(super::distill_env_output(input), input);
    }

    /// A single-file `grep -n` keeps every match, through the real routing (#316).
    #[test]
    fn a_single_file_numbered_grep_keeps_every_match() {
        let input = "\
1:# Carrier / partner connectivity alerts. Fire on the blackbox probe_success metric
9:#   1. CarrierConnectivityAllDown (critical) -- absent(probe_success{tier=carrier}==1):
14:#      targets (e.g. a service that is simply off), so day-one does not page for
26:  instanceSelector:
49:        description: Every Carrier-tier target on the connectivity probe has been unreachable for 5m (or the probe stopped reporting).
67:            expr: absent(probe_success{tier=\"carrier\"} == 1)
114:        summary: \"{{ $labels.service }} ({{ $labels.instance }}) is unreachable from 10.0.0.4\"
115:        description: The connectivity probe to {{ $labels.service }} at {{ $labels.instance }} (tier {{ $labels.tier }}) has failed for 10m.
117:          1. Reproduce: az ssh vm --ip 10.0.0.4 -- 'nc -zvw3 <host> <port>'
118:          2. Is only this one target down, or several? Several carrier-tier targets = suspect the tunnel
119:          3. One target only = likely the remote service/port, not the network.
131:            expr: (probe_success{tier=~\"carrier|partner\"} == 0) and (max_over_time(probe_success[6h]) == 1)
";
        let cmd = "grep -n probe_success alerting/carrier-connectivity.yaml";
        let segments = crate::pipeline::scorer::score_with_command(input, cmd, None);
        let out = crate::distillers::distill_with_command(&segments, input, cmd, None);

        for line_no in [
            "1:", "9:", "14:", "26:", "49:", "67:", "114:", "115:", "117:", "118:", "119:", "131:",
        ] {
            assert!(
                out.contains(line_no),
                "match {line_no} was dropped; a grep pattern is the caller's filter: {out}"
            );
        }
    }

    use super::*;

    fn redacted(line: &str) -> bool {
        redact_sensitive_assignments(line).is_some()
    }

    #[test]
    fn delivers_a_tuple_of_field_names_under_a_bare_key() {
        assert!(!redacted(r#"KEY = ("trace", "seq", "block")"#));
    }

    #[test]
    fn delivers_a_list_of_field_names_under_a_key_suffix() {
        assert!(!redacted(r#"primary_key = ["id", "name"],"#));
    }

    #[test]
    fn redacts_a_secret_shaped_value_under_a_weak_key() {
        let hex = "9f86d081884c7d659a2feaeb0c55e0f1";
        for line in [
            format!(r#"KEY = "{hex}""#),
            format!(r#"KEY = ["{hex}"]"#),
            format!(r#"mailgun_key = "key-{hex}""#),
            r#"KEY = ["sk-ant-placeholdersecret"]"#.to_string(),
            r#"cache_key = "sk-ant-placeholdersecret""#.to_string(),
        ] {
            assert!(redacted(&line), "delivered: {line}");
        }
        // Names keep passing: a short run, or a long one with no digit.
        for line in [
            r#"ssh_key = "id_ed25519""#,
            r#"sort_key = "created_at_timestamp_field""#,
            r#"KEY = ("trace", "seq")"#,
        ] {
            assert!(!redacted(line), "redacted: {line}");
        }
    }

    #[test]
    fn redacts_a_list_holding_a_mixed_case_element() {
        assert!(redacted(r#"KEY = ["Ab3dEf9Gh2"]"#));
    }

    /// Source that opens on this line and holds its value on a later one (#1113).
    #[test]
    fn delivers_an_opening_bracket_an_open_call_and_a_regex() {
        for line in [
            "SECRET_NAME = re.compile(",
            r#"API_TOKEN = re.compile(r"x")"#,
            r#"SECRET_RE = re.compile(r"^\.env$", re.I | re.M)"#,
            "TOKEN_PATTERNS = [",
            "AUTH_HEADERS = {",
            "DB_PASSWORD = Regex::new(",
        ] {
            assert!(!redacted(line), "redacted: {line}");
        }
        // A digit or no qualifier before `(` can be a password; a quoted argument
        // to any other call can be the credential.
        for line in [
            "PASSWORD=abc123(",
            "PASSWORD=my.pass1(",
            "PASSWORD=hunter(",
            r#"API_TOKEN = decrypt("opaque-private-value")"#,
            // A regex constructor followed by more expression (#1139 review).
            r#"API_TOKEN = re.compile("x").sub("", decrypt("opaque-private-value"))"#,
            r#"API_TOKEN = re.compile("x") + "opaque-private-value""#,
        ] {
            assert!(redacted(line), "delivered: {line}");
        }
    }

    /// `ON CONFLICT DO UPDATE SET col = excluded.col` names a column (#1119).
    #[test]
    fn delivers_a_reference_to_the_keys_own_name() {
        for line in [
            "  monthly_llm_token_limit = excluded.monthly_llm_token_limit,",
            "  api_key = EXCLUDED.api_key;",
        ] {
            assert!(!redacted(line), "redacted: {line}");
        }
        for line in [
            "api_key = excluded.other_key",
            "api_key = cfg.api_key",
            "PASSWORD=correct.horse.battery",
        ] {
            assert!(redacted(line), "delivered: {line}");
        }
    }

    /// A quoted sentence under a secret-sounding key is advice, not a secret (#1209).
    #[test]
    fn delivers_a_quoted_sentence_under_a_secret_key() {
        for line in [
            r#""private_key": "Replace the key pair, remove the old public key everywhere it is trusted.","#,
            r#"api_key = "Rotate it in the console, then check usage.""#,
            r#"  secret_key: 'Keep this out of version control and rotate it often.'"#,
        ] {
            assert!(!redacted(line), "redacted: {line}");
        }
    }

    #[test]
    fn redacts_a_quoted_secret_next_to_a_sentence_key() {
        let random = "Zq7".repeat(9);
        let spaced = format!("{} {} {}", "Zq7Lm2Xv9", "Kp4Rt8Yw3", "Hn6Bc5Dj1");
        let pem = format!("-----BEGIN {} KEY-----", "PRIVATE");
        for line in [
            format!(r#""private_key": "{random}","#),
            format!(r#"api_key = "{random}""#),
            format!(r#"api_key = "{spaced}""#),
            format!(r#""private_key": "{pem}","#),
        ] {
            assert!(redacted(&line), "delivered, length {}", line.len());
        }
    }

    /// Punctuation chunks are not words, so one word cannot pass as a sentence (#1209 review).
    #[test]
    fn redacts_a_value_padded_with_punctuation_chunks() {
        let word = "hunter".repeat(2);
        for line in [
            format!(r#"PASSWORD="{word} , , !""#),
            format!(r#""private_key": "{word} . . . .","#),
            format!(r#"  secret_key: '{word} ! ! ! !'"#),
        ] {
            assert!(redacted(&line), "delivered, length {}", line.len());
        }
    }

    /// Odd shapes neither panic nor change the verdict (#1209 review).
    #[test]
    fn handles_odd_quoted_values_without_panicking() {
        let sentence = "Rotate the key then check usage again.";
        let long = format!("{} end.", "word ".repeat(5000));
        let cases: Vec<(String, bool)> = vec![
            (format!(r#"api_key = "{sentence}"#), false),
            (r#"api_key = "    ""#.to_string(), false),
            (
                "api_key = \"Rotate\tthe\tkey\tthen\tcheck.\"".to_string(),
                false,
            ),
            (
                "api_key = \"Rotate\u{3000}the\u{3000}key\u{3000}then\u{3000}check.\"".to_string(),
                false,
            ),
            (format!(r#"api_key = "{long}""#), false),
            (r#"api_key = """#.to_string(), false),
            (r#""private_key": "","#.to_string(), false),
            (format!(r#""private_key": "{}","#, "Zq7".repeat(9)), true),
        ];
        for (line, hidden) in cases {
            assert_eq!(redacted(&line), hidden, "length {}", line.len());
        }
    }

    /// `SSH_ASKPASS_REQUIRE=force` is a mode, and the command after it was lost (#1136).
    #[test]
    fn delivers_askpass_settings_and_the_command_after_them() {
        let line =
            "  printf x | SSH_ASKPASS=$A SSH_ASKPASS_REQUIRE=force DISPLAY=:0 setsid -w ssh host";
        assert!(!redacted(line), "redacted: {line}");
        assert!(!redacted("GIT_ASKPASS=/usr/lib/git-core/askpass"));
        assert!(redacted("SSH_PASS=hunter2"));
    }

    /// The runner's path and ref variables are not credentials; a workflow line that
    /// set one lost its value and the command after it (#1281).
    #[test]
    fn delivers_github_runner_variables_and_the_command_after_them() {
        for line in [
            r#"  GITHUB_STEP_SUMMARY="$tmp/body.md" run a b"#,
            "GITHUB_STEP_SUMMARY=/tmp/x.md run a",
            r#"  GITHUB_OUTPUT="$tmp/o" run a"#,
            "export GITHUB_ENV=/home/runner/work/_temp/env",
            "GITHUB_SHA=0cd749fc61c2b9a682d03741af585710510f1a07",
        ] {
            assert!(!redacted(line), "redacted: {line}");
        }
        assert!(redacted("GITHUB_TOKEN=ghx_notarealtokenvalue123"));
        assert!(redacted("GITHUB_PAT=ghx_notarealtokenvalue123"));
        assert!(redacted("GITHUB_APP_PRIVATE_KEY=Zq7Zq7Zq7Zq7Zq7Zq7"));
    }

    #[test]
    fn redacts_a_list_under_a_strong_key() {
        assert!(redacted(r#"API_KEY = ["abc123def"]"#));
    }

    #[test]
    fn redacts_a_list_that_never_closes() {
        assert!(redacted(r#"KEY = ("abc", "x""#));
    }

    #[test]
    fn redacts_an_empty_looking_list_with_a_secret_after_it() {
        assert!(redacted("KEY = () abc"));
    }

    /// Each grep section is counted above its own rows (#247).
    #[test]
    fn counts_grep_matches_per_section_not_per_payload() {
        let mut input = String::from("---sep---\n");
        for i in 0..6 {
            input.push_str(&format!("/mem/note{i}.md:1:cloudflare token notes\n"));
            input.push_str(&format!("/mem/note{i}.md:2:more cloudflare config here\n"));
        }

        let out = distill_grep_output(&input);

        // The first command's answer comes first, with no count.
        assert!(
            out.starts_with("---sep---"),
            "the first command found nothing, so the separator must come first:\n{out}"
        );

        let (before, after) = out.split_once("---sep---").expect("separator survives");
        assert!(
            !before.contains("grep:"),
            "no count may stand above output it does not describe:\n{out}"
        );
        assert!(
            after.starts_with("\ngrep: 12 matches in 6 files"),
            "the count belongs immediately above the rows it counts:\n{out}"
        );
    }

    /// A single grep still gets one count at the top.
    #[test]
    fn still_counts_a_single_grep_once_at_the_top() {
        let mut input = String::new();
        for i in 0..6 {
            input.push_str(&format!("/src/mod{i}.rs:1:fn handler() {{\n"));
            input.push_str(&format!("/src/mod{i}.rs:2:    let handler = 1;\n"));
        }

        let out = distill_grep_output(&input);

        assert!(
            out.starts_with("grep: 12 matches in 6 files"),
            "one command is one section:\n{out}"
        );
        assert_eq!(out.matches("grep:").count(), 1, "exactly one count:\n{out}");
    }

    /// Only `tree`'s closing report identifies tree output (#236).
    #[test]
    fn detects_tree_output_only_by_what_tree_alone_prints() {
        let real: Vec<&str> = vec![
            "src",
            "├── main.rs",
            "├── pipeline",
            "└── distillers",
            "",
            "2 directories, 2 files",
        ];
        assert!(is_tree_output(&real));

        // `--noreport`: the connectors must be the whole shape.
        let noreport: Vec<&str> = vec!["src", "├── main.rs", "├── pipeline", "└── distillers"];
        assert!(is_tree_output(&noreport));

        let mut doc: Vec<&str> = vec!["# Development Guide", "", "Guide for contributors.", ""];
        doc.extend(["```", "src/", "├── main.rs", "└── pipeline/", "```", ""]);
        doc.extend(std::iter::repeat_n("Prose line about the pipeline.", 20));
        assert!(!is_tree_output(&doc));

        let source: Vec<&str> = vec![
            "fn distill_tree_output(input: &str) -> String {",
            "    // Look for summary line \"N directories, M files\"",
            "    let summary_line = input.lines().find(|l| {",
            "        t.contains(\"director\") && t.contains(\"file\")",
            "    });",
            "}",
        ];
        assert!(!is_tree_output(&source));
    }

    /// HCL identifiers survive; `ANTHROPIC_API_KEY` stays redacted (#486).
    #[test]
    fn keeps_hcl_identifiers_and_still_redacts_real_secrets() {
        let input = "local_network_gateway_key = \"lng-example-staging\"\n\
                     primary_key = \"lng-example\"\n\
                     ssh_key = \"not-a-secret-name\"\n\
                     ANTHROPIC_API_KEY=sk-ant-abc123\n\
                     API_KEY=aGVsbG93b3JsZGJhc2U2NGlzaHZhbHVl\n";
        let out = redact_sensitive_assignments(input).expect("two secrets are still redacted");

        for kept in ["lng-example-staging", "lng-example", "not-a-secret-name"] {
            assert!(out.contains(kept), "identifier destroyed: {kept}\n{out}");
        }
        for gone in ["sk-ant-abc123", "aGVsbG93b3JsZGJhc2U2NGlzaHZhbHVl"] {
            assert!(!out.contains(gone), "secret delivered: {gone}\n{out}");
        }
        assert!(
            out.starts_with("[CONTEXERE: 2 sensitive value(s) redacted]"),
            "a cut with no marker is a silent one: {out}"
        );
        assert!(
            out.contains("local_network_gateway_key = \"lng-example-staging\""),
            "the surrounding syntax has to survive so the line still parses: {out}"
        );
    }

    /// React `key={...}` props survive (#530).
    #[test]
    fn keeps_jsx_key_props_and_still_redacts_a_json_credential() {
        let tsx = "const rows = items.map((item) => (\n  <li\n    className=\"row\"\n    key={item}\n  >\n    {item}\n  </li>\n))\n";
        assert!(
            redact_sensitive_assignments(tsx).is_none(),
            "nothing in this file is a credential, so the file is delivered as written"
        );

        // `GOOGLE_CREDENTIALS` matches a strong pattern, so the JSON value stays redacted.
        let env = "GOOGLE_CREDENTIALS={\"type\":\"service_account\",\"private_key\":\"abc\"}\n";
        let out = redact_sensitive_assignments(env).expect("a JSON credential is still a secret");
        assert!(!out.contains("service_account"), "secret delivered:\n{out}");
    }

    /// A Python `key=lambda` comparator survives; a strong key holding the same
    /// shape is still a secret (#908).
    #[test]
    fn keeps_a_lambda_key_and_still_redacts_a_strong_key() {
        let py = "ordered = sorted(\n    pairs,\n    key=lambda t: (t[0], t[1]),\n    sort_key=lambda t: t[1],\n)\n";
        assert!(
            redact_sensitive_assignments(py).is_none(),
            "a comparator is code, so the file is delivered as written"
        );
        assert!(redact_assignment("key", "(lambda t: t[0]),").is_none());
        assert!(redact_assignment("key", "lambda\tt: t[0],").is_none());
        assert!(redact_assignment("TOKEN", "=lambda").is_some());
        assert!(redact_assignment("PASSWORD", "lambda x: x").is_some());
        assert!(redact_assignment("api_key", "lambdas3cr3t").is_some());
    }

    /// A URL without credentials is delivered; one carrying them is not (#894).
    #[test]
    fn keeps_a_url_without_credentials_and_redacts_one_with_them() {
        let env =
            "DATABASE_URL=postgres://localhost:5432/appdb\nREDIS_URL=\"redis://cache:6379/0\"\n";
        assert!(
            redact_sensitive_assignments(env).is_none(),
            "host, port and database are what the line is read for"
        );
        for (key, value) in [
            ("DATABASE_URL", "postgres://app:pw@db:5432/x"),
            ("MONGO_URL", "mongodb://db/x?authSource=admin&password=pw"),
            ("REDIS_URL", "redis://:pw@cache:6379"),
            ("DATABASE_URL", "localhost:5432"),
            (
                "API_WEBHOOK_URL",
                "https://hooks.slack.com/services/T1/B2/secret",
            ),
            ("DATABASE_URL", "\"postgres://app:\"\"pw@db/x\""),
        ] {
            assert!(
                redact_assignment(key, value).is_some(),
                "{key}={value} delivered"
            );
        }
    }

    /// A path says where a secret lives, not what it is (#950). Base64 can start
    /// with `/`, so anything that could be one stays hidden.
    #[test]
    fn keeps_a_path_to_a_secret_and_redacts_what_only_looks_like_one() {
        let script = "KEY=/etc/app/backup_ed25519\nTOKEN_FILE=/run/secrets/api_token\nSSH_KEY=\"~/.ssh/id_ed25519\"\nPUB=/etc/app/backup.pub\n";
        assert!(
            redact_sensitive_assignments(script).is_none(),
            "the path is what a runbook or a script review needs"
        );
        for (key, value) in [
            ("API_TOKEN", "/aB3x9Kq2Lm8Zr4/Tv7Wc1Np6Qs0Yd5"),
            ("SECRET", "/yQ2k8bR+Zz/Pq9wE=="),
            ("PASSWORD", "/hunter2"),
            ("TOKEN_FILE", "/run/secrets/x:y"),
            ("KEY", "/home/me@host/key"),
            ("KEY", "/tmp/a b"),
            ("KEY", "relative/path/key"),
            ("KEY", "\"/etc/app/key\"glued-secret"),
            ("API_TOKEN", "/Ab3dEf/Gh4jKlMn"),
            ("KEY", "/Ab3dEf/Gh4jKlMn"),
            ("API_TOKEN", "/etc/app/token"),
            ("SECRET", "~/abc/def"),
        ] {
            assert!(
                redact_assignment(key, value).is_some(),
                "{key}={value} delivered"
            );
        }
    }

    /// `apiKey = ""` is empty, and a redacted value keeps its comma (#726).
    #[test]
    fn keeps_empty_defaults_and_the_punctuation_after_a_secret() {
        let tsx = "export function Demo({\n  open,\n  apiKey = \"\",\n  token = \"\",\n  label = \"hello\",\n}) {\n  return null;\n}\n";
        assert!(
            redact_sensitive_assignments(tsx).is_none(),
            "an empty string is not a credential whatever the key is called"
        );

        assert_eq!(
            redact_assignment("  apiKey ", " \"sk-ant-realsecret123\","),
            Some(" \"[REDACTED]\",".to_string())
        );
        assert_eq!(
            redact_assignment("password", "'hunter2';"),
            Some("'[REDACTED]';".to_string())
        );

        // Non-punctuation past the closing quote goes with the value.
        for (key, value, expected) in [
            ("API_KEY", " \"sk-one\" \"sk-two\"", " \"[REDACTED]\""),
            ("API_KEY", " \"\"sk-secret\"", " \"[REDACTED]\""),
            ("password", " \'\'hunter2\'", " \'[REDACTED]\'"),
        ] {
            assert_eq!(
                redact_assignment(key, value),
                Some(expected.to_string()),
                "{key}={value} kept a literal the reader should not see"
            );
        }
    }

    /// A call is a reference whatever its arguments look like, as long as no
    /// quote holds a literal and it is one call, not two (#980).
    #[test]
    fn keeps_a_call_whose_arguments_carry_colons_commas_or_spaces() {
        for (key, value) in [
            (
                "api_response",
                " PaymentClient.new.chat(query: query, history: history)",
            ),
            // A long CamelCase class is a callee, not a literal (#980 review replay).
            (
                "api_response",
                " BillingGatewayClient.new.chat(query: query)",
            ),
            ("api_key", " fetch_key(:billing)"),
            // What the #783 rule delivered keeps being delivered (#980 review).
            ("token", " get_token(refresh_token_v2)"),
            ("api_response", " wrap(BillingGatewayClient.new())"),
            ("token", " Settings.fetch(:api, default: nil)"),
            ("secret", " vault.read(path, version)"),
            // A chain closes a call before the end (#980 review).
            ("token", " Client.new().get_token()"),
            ("token", " cfg[:auth].fetch(:token)"),
        ] {
            assert_eq!(
                redact_assignment(key, value),
                None,
                "{key}={value} is a call, and was destroyed"
            );
        }
    }

    #[test]
    fn keeps_parenthesized_expressions() {
        let code = "key = (value or \"\").strip()\n\
                    key = value.strip()\n\
                    key = (value).strip()\n\
                    key = (value.strip())\n\
                    key = (((value)))\n\
                    token = (get_token())\n\
                    token = (raw or \"\").strip()\n\
                    key = (\"a\" if v else \"b\")\n\
                    key = (value)\n";
        assert_eq!(
            redact_sensitive_assignments(code),
            None,
            "parenthesized code must reach the agent unchanged"
        );
    }

    #[test]
    fn redacts_literals_inside_parenthesized_expressions() {
        for line in [
            "password = (correct-horse-battery-staple)\n",
            "PASSWORD=(correcthorsebatterystaple)\n",
            "export DB_PASSWORD=(hunterhunter)\n",
            "token = (raw)\n",
            "token = (raw or \"sk-ant-realsecret123456\").strip()\n",
            "key = (\"a\" if v else \"sk-ant-realsecret123456\")\n",
            "token = (raw or \"hunter2\").strip()\n",
            "token = (sk-ant-placeholdersecret)\n",
        ] {
            let out = redact_sensitive_assignments(line)
                .unwrap_or_else(|| panic!("a literal credential is hidden: {line}"));
            assert!(out.contains("[REDACTED]"), "literal not marked: {out}");
            assert!(
                !out.contains("sk-ant-realsecret123456"),
                "secret delivered: {out}"
            );
        }
    }

    #[test]
    fn redacts_parenthesized_expressions_beyond_the_nesting_limit() {
        let depth = MAX_PARENTHESES_DEPTH + 1;
        let expression = format!("{}value{}", "(".repeat(depth), ")".repeat(depth));
        let input = format!("TOKEN={expression}");
        let out = redact_sensitive_assignments(&input).expect("excessive nesting is redacted");
        assert!(out.contains("TOKEN=[REDACTED]"), "{out}");
        assert_eq!(out.lines().nth(1), Some("TOKEN=[REDACTED]"));
    }

    /// The widened call rule still refuses what could hold a credential (#980).
    #[test]
    fn still_hides_a_quoted_argument_or_a_second_call() {
        for (key, value) in [
            ("token", " auth(user, \"hunter2\")"),
            ("token", " login(user: 'ghp_realLookingValue1234')"),
            ("api_key", " f(x) g(sk_live_realLookingValue)"),
            ("token", " f(x) g(hunter2)"),
            ("api_key", " (sk_live_realLookingValue)"),
            ("secret", " wrap(x)tail"),
            // A literal written as a symbol or a bare word (#980 review).
            ("api_key", " String(:sk_live_realLookingValue)"),
            ("api_key", " fetch(:Xq7Zb2Lm9Pw4Rt8Kd3Vn)"),
        ] {
            assert!(
                redact_assignment(key, value).is_some(),
                "{key}={value} could carry a credential and was delivered"
            );
        }
    }

    /// Calls and null literals survive; every case that could hide a credential
    /// stays redacted (#783). Two rows #783 asked for are refused on purpose.
    #[test]
    fn a_reference_names_a_credential_and_a_literal_holds_one() {
        for (key, value) in [
            ("token", " token.strip()"),
            ("token", " get_token()"),
            ("token", " self.session.refresh()"),
            ("token", " None"),
            ("token", " null"),
            ("PASSWORD", " os.getenv()"),
        ] {
            assert_eq!(
                redact_assignment(key, value),
                None,
                "{key}={value} names a value rather than holding one, and was destroyed"
            );
        }

        for (key, value) in [
            // A bare identifier: `hunter2`'s shape (#559).
            ("token", " other_var"),
            // A quoted argument that is not a source name: no underscore, as base32.
            ("token", " os.environ[\"TOK\"]"),
            ("token", " decrypt(\"ghp_realLookingValue1234\")"),
            ("token", " \"ghp_realLookingValueHere1234\""),
            ("token", " token.strip() \"sk-ant-real\""),
            ("PASSWORD", " hunter2"),
            // PR #784 review: a dotted reference looks like a dotted credential.
            ("TOKEN", " v1.secret.form"),
            ("api_key", " cfg.api_key"),
            ("secret", " self.secret"),
            // A JWT is dotted alphanumeric runs.
            (
                "token",
                " eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjMifQ.dBjftJeZ4CVP",
            ),
        ] {
            assert!(
                redact_assignment(key, value).is_some(),
                "{key}={value} could carry a credential and was delivered"
            );
        }
    }

    /// A call or subscript reads a key from a file, the environment or a prompt
    /// (#1251). The quoted argument names the source, so the line stays readable.
    #[test]
    fn delivers_a_key_read_from_a_named_source() {
        for (key, value) in [
            ("b_key", r#" open("cfg.txt").read()"#),
            ("c_key", r#" os.environ["API_TOKEN"]"#),
            ("d_key", r#" os.environ.get("API_TOKEN")"#),
            ("e_key", " env[name]"),
            ("f_password", r#" input("password: ")"#),
            ("i_key", r#" load_key("~/.example-api-key")"#),
            ("password", r#" str(getpass ("Password: "))"#),
        ] {
            assert_eq!(
                redact_assignment(key, value),
                None,
                "{key} {value} was redacted"
            );
        }
        for (key, value) in [
            ("token", r#" login("admin", "hunter2")"#),
            ("token", r#" os.environ.get("JBSWY3DPEHPK3PXP")"#),
            ("token", r#" decrypt("opaque-private-value")"#),
            ("token", r#" cfg["token"]"#),
            ("token", r#" f("cfg.txt") "sk-ant-real""#),
            // A file-shaped password under a call that reads nothing (#1269 review).
            ("password", r#" str("summer.txt")"#),
            ("token", r#" wrap("API_TOKEN")"#),
            ("password", r#" str("password: ")"#),
        ] {
            assert!(
                redact_assignment(key, value).is_some(),
                "{key} {value} was delivered"
            );
        }
    }

    /// A bare `pass` count survives; `passwd` and qualified keys stay secret (#559).
    #[test]
    fn a_bare_pass_is_a_counter_and_a_qualified_one_is_still_a_secret() {
        for (key, value) in [
            ("pass", "3/3"),
            ("pass", "10"),
            ("fail", "3/3"),
            ("passed", "3/3"),
            ("PASS", "$((PASS + 1))"),
            ("pass", "8,skipping=1"),
            ("PASS", "8,skipped=1,failed=0"),
        ] {
            assert_eq!(
                redact_assignment(key, value),
                None,
                "{key}={value} carries no credential and was destroyed"
            );
        }

        for (key, value) in [
            ("password", "hunter2"),
            ("passwd", "hunter2"),
            ("db_pass", "hunter2"),
            ("PGPASSWORD", "hunter2"),
            // A password, so it stays redacted, against the issue's ask (#559 review).
            ("pass", "hunter2"),
        ] {
            assert!(
                redact_assignment(key, value).is_some(),
                "{key}={value} is a credential and was delivered in full"
            );
        }

        // Built at runtime so no key-shaped literal sits in the source (#1232).
        for key in ["pass", "PASS"] {
            for value in [
                format!("{},{}", "x".repeat(12), "9".repeat(12)),
                format!("{}=1,{}", "a".repeat(3), "Zq7".repeat(8)),
                format!("{}={}", "ghp_", "A1b2".repeat(9)),
                format!("8,{}", "k3Y9".repeat(6)),
                // A password holding `=` reads like a pair, so a leading count is required.
                format!("\"{}={}\"", "Winter", "2026"),
                format!("{}={}", "Winter", "2026"),
            ] {
                assert!(
                    redact_assignment(key, &value).is_some(),
                    "a secret after a count was delivered in full under {key}"
                );
            }
        }

        // Only the bare key is a counter.
        assert!(redact_assignment("db_pass", "8,skipping=1").is_some());
    }

    /// The four lines of #1232: a counter with `key=number` pairs is kept at line start.
    #[test]
    fn keeps_a_pass_counter_with_pairs_at_line_start() {
        let text = "pass=8,skipping=1\npass=15\nresult: pass=8,skipping=1\nfail=1,pass=14";
        assert_eq!(redact_sensitive_assignments(text), None);
    }

    #[test]
    fn keeps_a_comparison_and_still_redacts_an_assignment_beside_it() {
        let code = "firstToken === \"py\" ||\n\
                    \x20 firstToken === \"py\"\n\
                    token == \"py\"\n\
                    token => token.trim()\n\
                    token =~ /^sk-/\n\
                    API_TOKEN = \"tok-a1b2c3d4e5f6\"\n\
                    API_TOKEN=tok-a1b2c3d4e5f6\n";
        let out = redact_sensitive_assignments(code).expect("the two assignments are redacted");

        for kept in [
            "firstToken === \"py\" ||",
            "  firstToken === \"py\"",
            "token == \"py\"",
            "token => token.trim()",
            "token =~ /^sk-/",
        ] {
            assert!(out.contains(kept), "comparison destroyed: {kept}\n{out}");
        }
        assert!(!out.contains("a1b2c3d4e5f6"), "secret delivered\n{out}");
        assert!(out.starts_with("[CONTEXERE: 2 sensitive"), "{out}");
    }

    /// The command after a quoted credential survives; glued or second literals do not (review of
    /// #904).
    #[test]
    fn a_quoted_credential_keeps_the_command_after_it() {
        let out = redact_sensitive_assignments(
            "API_TOKEN=\"tok-a1b2c3d4e5\" ./bin/app serve --port=80 &\n\
             PASSWORD=\"abc\"def9x8y7\n\
             API_KEY=\"\" \"sk-q1w2e3r4t5\"\n\
             API_TOKEN=\"tok-z9y8x7w6\" APP_PASSWORD=sup3rsecret ./bin/app serve &\n",
        )
        .expect("four lines with credentials");
        assert!(
            out.contains("API_TOKEN=\"[REDACTED]\" ./bin/app serve --port=80 &"),
            "{out}"
        );
        for gone in [
            "a1b2c3d4e5",
            "def9x8y7",
            "q1w2e3r4t5",
            "z9y8x7w6",
            "sup3rsecret",
        ] {
            assert!(!out.contains(gone), "secret delivered: {gone}\n{out}");
        }
    }

    /// Unchanged lines come back byte for byte, with no marker (#866).
    #[test]
    fn redacting_in_place_changes_only_the_line_that_held_the_value() {
        let doc = "a: 1  \r\nenv: |\r\n  API_TOKEN=tok-a1b2c3d4e5f6\r\nb: 2\n";
        let (out, count) = redact_in_place(doc).expect("one value");
        assert_eq!(count, 1);
        assert_eq!(out, "a: 1  \r\nenv: |\r\n  API_TOKEN=[REDACTED]\r\nb: 2\n");
        assert!(redact_in_place("a: 1\nb: 2\n").is_none());
    }

    /// A password opening with `=`, `>` or `~` is still redacted (review of #900).
    #[test]
    fn a_credential_that_opens_with_an_operator_character_is_still_redacted() {
        let env = "PASSWORD=~r4nd0m!x\nAPI_TOKEN==tok-a1b2c3d4e5f6\nSECRET=>q9w8e7r6\n";
        for out in [
            redact_sensitive_assignments(env).expect("all three are credentials"),
            distill_env_output(env),
        ] {
            for gone in ["r4nd0m", "a1b2c3d4e5f6", "q9w8e7r6"] {
                assert!(!out.contains(gone), "secret delivered: {gone}\n{out}");
            }
        }
    }

    /// A color escape in front of the key no longer hides the credential (#1038).
    #[test]
    fn redacts_a_credential_behind_a_color_escape() {
        let out =
            redact_sensitive_assignments("\x1b[32mDB_PASSWORD=canary-ansi-1038\x1b[0m\nlog line\n")
                .expect("a credential");
        assert!(!out.contains("canary-ansi-1038"), "{out}");
    }

    /// A plain credential beside a colored one does not stop the colored one being
    /// found (#1040 review).
    #[test]
    fn redacts_a_colored_credential_beside_a_plain_one() {
        let line = "DB_PASSWORD=first-secret \x1b[32mAPI_TOKEN=second-secret-1040\x1b[0m ./app &\n";
        let out = redact_sensitive_assignments(line).expect("a credential");
        assert!(!out.contains("second-secret-1040"), "{out}");
    }

    /// A colored word inside one value stays hidden with the rest of it (#1040 review).
    #[test]
    fn keeps_a_whole_value_hidden_across_a_color_escape() {
        let out = redact_sensitive_assignments("DB_PASSWORD=correct \x1b[32mB=horse-1040\x1b[0m\n")
            .expect("a credential");
        assert!(!out.contains("horse-1040"), "{out}");
    }

    /// Color with no credential is left alone.
    #[test]
    fn leaves_a_colored_line_without_a_credential() {
        assert_eq!(
            redact_sensitive_assignments("\x1b[32mINFO build ok\x1b[0m\n"),
            None
        );
    }

    /// Expansions survive, literals starting with `$` do not (#532).
    #[test]
    fn keeps_shell_expansions_and_still_redacts_literal_secrets() {
        let script = "PASS=$((PASS + 1))\n\
                      TOKEN=${GITHUB_TOKEN}\n\
                      AUTH=$(cat /tmp/t)\n\
                      SECRET=$MY_SECRET\n\
                      PASSWORD=\"$3cr3t!\"\n\
                      API_KEY=sk-ant-realsecret123\n";
        let out = redact_sensitive_assignments(script).expect("two literals are still redacted");

        for kept in [
            "$((PASS + 1))",
            "${GITHUB_TOKEN}",
            "$(cat /tmp/t)",
            "$MY_SECRET",
        ] {
            assert!(out.contains(kept), "expansion destroyed: {kept}\n{out}");
        }
        for gone in ["3cr3t!", "sk-ant-realsecret123"] {
            assert!(!out.contains(gone), "secret delivered: {gone}\n{out}");
        }
    }

    #[test]
    fn test_env_redaction_removes_secrets() {
        let input = "ANTHROPIC_API_KEY=sk-ant-abc123\nHOME=/home/user\nGITHUB_TOKEN=ghp_secret";
        let result = distill_env_output(input);
        assert!(
            !result.contains("sk-ant-abc123"),
            "API key should be redacted"
        );
        assert!(
            !result.contains("ghp_secret"),
            "GitHub token should be redacted"
        );
        assert!(
            result.contains("[REDACTED]"),
            "Should contain [REDACTED] marker"
        );
    }

    #[test]
    fn test_env_redaction_covers_all_sensitive_patterns() {
        let input = [
            "SECRET_KEY=mysecret",
            "TOKEN=mytoken",
            "API_KEY=myapikey",
            "PASSWORD=mypassword",
            "AUTH_TOKEN=myauth",
            "DATABASE_URL=postgres://app:secret@db:5432/x",
            "AWS_SECRET_ACCESS_KEY=awssecret",
            "OPENAI_API_KEY=sk-abc",
            "GEMINI_API_KEY=gem-abc",
            "HOME=/home/user",
            "PATH=/usr/bin",
            "SHELL=/bin/zsh",
            "TERM=xterm",
            "EDITOR=vim",
        ]
        .join("\n");

        let result = distill_env_output(&input);
        assert!(!result.contains("mysecret"));
        assert!(!result.contains("mytoken"));
        assert!(!result.contains("myapikey"));
        assert!(!result.contains("mypassword"));
        assert!(!result.contains("myauth"));
        assert!(!result.contains("app:secret"));
        assert!(!result.contains("awssecret"));
        assert!(!result.contains("sk-abc"));
        assert!(!result.contains("gem-abc"));
    }

    #[test]
    fn test_grep_detection() {
        let lines = vec![
            "src/main.rs:10:fn main() {",
            "src/lib.rs:5:pub mod test;",
            "src/utils.rs:20:fn helper() {",
        ];
        assert!(is_grep_output(&lines));
    }

    #[test]
    fn test_ls_detection() {
        let lines = vec![
            "total 48",
            "drwxr-xr-x  5 user staff  160 Apr  5 10:00 .",
            "-rw-r--r--  1 user staff 1024 Apr  5 10:00 file.txt",
        ];
        assert!(is_ls_output(&lines));
    }

    #[test]
    fn test_find_detection() {
        let lines = vec![
            "./src/main.rs",
            "./src/lib.rs",
            "./src/utils.rs",
            "./Cargo.toml",
        ];
        assert!(is_find_output(&lines));
    }

    #[test]
    fn test_tree_detection() {
        let lines = vec![
            ".",
            "├── src",
            "│   ├── main.rs",
            "│   └── lib.rs",
            "└── Cargo.toml",
        ];
        assert!(is_tree_output(&lines));
    }

    #[test]
    fn test_env_detection() {
        let lines = vec![
            "HOME=/home/user",
            "PATH=/usr/bin",
            "SHELL=/bin/zsh",
            "TERM=xterm",
            "EDITOR=vim",
            "LANG=en_US.UTF-8",
        ];
        assert!(is_env_output(&lines));
    }

    fn rebuild_grep(output: &str) -> Vec<String> {
        let mut header = "";
        let mut lines = Vec::new();
        for line in output.lines().skip(1) {
            match line.strip_prefix("  ") {
                Some(rest) => lines.push(format!("{}:{}", header, rest)),
                None => header = line,
            }
        }
        lines
    }

    #[test]
    fn states_each_grep_path_once_instead_of_per_match() {
        // A path long enough for hoisting to pay.
        let input = "src/pipeline/registry.rs:10:fn main() {\n\
                     src/pipeline/registry.rs:20:    println!(\"hello\");\n\
                     src/pipeline/registry.rs:30:}\n\
                     src/pipeline/scorer.rs:5:pub mod test;";

        let result = distill_grep_output(input);

        assert!(
            result.contains("grep: 4 matches in 2 files"),
            "got: {result}"
        );
        assert_eq!(
            result.matches("src/pipeline/registry.rs\n").count(),
            1,
            "path should be stated once, not per match: {result}"
        );
    }

    /// Every match survives, error lines included.
    #[test]
    fn preserves_every_grep_match_including_errors() {
        let input = "src/pipeline/registry.rs:47:    return Err(AuthError::InvalidToken);\n\
                     src/pipeline/registry.rs:50:    panic!(\"fatal auth error\");\n\
                     src/pipeline/scorer.rs:10:fn connect() {\n\
                     src/pipeline/scorer.rs:20:fn query() {";

        let result = distill_grep_output(input);

        assert_eq!(
            rebuild_grep(&result),
            input.lines().collect::<Vec<_>>(),
            "output must reconstruct the input exactly: {result}"
        );
    }

    #[test]
    fn hands_back_grep_input_when_hoisting_would_grow_it() {
        // One match per file: hoisting would grow it.
        let input = "a.rs:1:x\nb.rs:1:y";

        assert_eq!(distill_grep_output(input), input);
    }

    #[test]
    fn factors_the_shared_find_prefix_losslessly() {
        let input = "/home/u/proj/src/lib.rs\n/home/u/proj/src/pipeline/mod.rs\n/home/u/proj/src/distillers/git.rs";

        let result = distill_find_output(input);

        assert!(
            result.starts_with("find: 3 paths under /home/u/proj/src/\n"),
            "got: {result}"
        );
        let rebuilt: Vec<String> = result
            .lines()
            .skip(1)
            .map(|l| format!("/home/u/proj/src/{}", l))
            .collect();
        assert_eq!(rebuilt, input.lines().collect::<Vec<_>>());
    }

    #[test]
    fn hands_back_find_input_when_paths_share_no_directory() {
        let input = "/usr/bin/ls\n/etc/hosts\n/var/log/syslog";

        assert_eq!(distill_find_output(input), input);
    }

    #[test]
    fn cuts_the_prefix_at_a_separator_not_mid_filename() {
        // `config` and `connect` share `con`, which is not a directory.
        let paths = ["/srv/app/config.rs", "/srv/app/connect.rs"];

        assert_eq!(common_dir_prefix(&paths), "/srv/app/");
    }

    #[test]
    fn cuts_the_prefix_on_a_char_boundary_for_non_ascii_paths() {
        // Shared bytes run into a multi-byte char.
        let paths = ["/srv/données/a.rs", "/srv/donné/b.rs"];

        assert_eq!(common_dir_prefix(&paths), "/srv/");
    }

    #[test]
    fn keeps_a_placeholder_url_password() {
        // Built from pieces, so no source line is a credential-shaped URL.
        for pw in ["pass", "Password", "example", "changeme", "xxxx", "***"] {
            let line = format!("postgres://user:{pw}@localhost/db");
            assert!(
                redact_in_place(&line).is_none(),
                "{pw} is a placeholder (#1210)"
            );
            let assigned = format!("DATABASE_URL=postgres://user:{pw}@localhost/db");
            assert!(
                redact_in_place(&assigned).is_none(),
                "{pw} under a key (#1210)"
            );
        }
        let assigned = format!(
            "DATABASE_URL=postgres://user:k8Q2v{}@localhost/db",
            "Lm4z".repeat(2)
        );
        assert!(
            redact_in_place(&assigned).is_some(),
            "a real one under a key is hidden"
        );
        let real = format!("postgres://user:k8Q2v{}@localhost/db", "Lm4z".repeat(2));
        let (out, n) = redact_in_place(&real).expect("a real-looking password is hidden");
        assert_eq!(n, 1);
        assert!(out.contains("user:[REDACTED]@localhost"));
    }
}
