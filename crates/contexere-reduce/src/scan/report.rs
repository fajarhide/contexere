//! Text and JSON renderings of a scan. Both read only kinds, fingerprints and masked routes.

use serde_json::{Value, json};

use super::detect::Tier;
use super::{Coverage, Finding, ScanResult};

const GENERIC_FIX: &str =
    "Rotate it where it was issued, then add its fingerprint to ignore with the date.";

/// What to do about a leaked key of this kind, from no-leaky's `scan.py` so both tools say the same.
pub fn fix_for(kind: &str) -> &'static str {
    match kind {
        "aws" => {
            "Deactivate the key in IAM, create a new one, check CloudTrail for its access key id."
        }
        "github" => {
            "Revoke it under GitHub Settings > Developer settings > Tokens, check the security log."
        }
        "anthropic" => {
            "Rotate it in the Anthropic Console under API keys, check usage for the key."
        }
        "openai" => "Rotate it in the OpenAI dashboard under API keys, check usage for the key.",
        "google" => {
            "Regenerate it in Google Cloud Console > Credentials, restrict it, check API metrics."
        }
        "slack" => "Revoke it in the Slack app's OAuth settings, check access logs.",
        "npm" => "Revoke it on npmjs.com under Access Tokens, check publish history.",
        "stripe" => {
            "Roll it in the Stripe Dashboard under Developers > API keys, check request logs."
        }
        "private_key" => {
            "Replace the key pair, remove the old public key everywhere it is trusted."
        }
        _ => GENERIC_FIX,
    }
}

fn thousands(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{} {}", thousands(n), if n == 1 { one } else { many })
}

fn when(f: &Finding) -> String {
    match (f.first, f.last) {
        (Some(a), Some(b)) if a != b => format!("{a} to {b}"),
        (_, Some(d)) | (Some(d), _) => d.to_string(),
        _ => "date unknown".into(),
    }
}

fn coverage_line(r: &ScanResult) -> String {
    let parts: Vec<String> = r
        .coverage
        .iter()
        .map(|(a, c)| match c {
            Coverage::Sessions(n) => format!("{} {}", a.label(), thousands(*n)),
            Coverage::NotFound => format!("{} not found", a.label()),
            Coverage::Unreadable => format!("{} unreadable", a.label()),
        })
        .collect();
    let total: usize = r
        .coverage
        .iter()
        .map(|(_, c)| if let Coverage::Sessions(n) = c { *n } else { 0 })
        .sum();
    let since = r.since.map(|d| format!(" since {d}")).unwrap_or_default();
    format!(
        "Scanned {}{since}: {}",
        plural(total, "session file", "session files"),
        parts.join(", ")
    )
}

pub fn render_text(r: &ScanResult) -> String {
    let mut o = format!("{}\n", coverage_line(r));
    if r.coverage.iter().all(|(_, c)| *c == Coverage::NotFound) {
        o.push_str("\nNo transcripts found for any agent, so there is nothing to scan.\n");
        return o;
    }
    if r.coverage.iter().any(|(_, c)| *c == Coverage::Unreadable) {
        o.push_str("Some transcripts could not be read, so those agents are not checked.\n");
    }
    if r.unreadable_lines > 0 {
        o.push_str(&format!(
            "{} could not be read.\n",
            plural(r.unreadable_lines, "line", "lines")
        ));
    }
    let act: Vec<&Finding> = r
        .findings
        .iter()
        .filter(|f| !f.ignored && f.tier != Tier::Public && !f.blocked_only())
        .collect();
    let blocked: Vec<&Finding> = r
        .findings
        .iter()
        .filter(|f| !f.ignored && f.tier != Tier::Public && f.blocked_only())
        .collect();
    let public: Vec<&Finding> = r
        .findings
        .iter()
        .filter(|f| !f.ignored && f.tier == Tier::Public)
        .collect();
    let ignored: Vec<&Finding> = r.findings.iter().filter(|f| f.ignored).collect();

    if act.is_empty() {
        o.push_str("\nNo secrets reached the provider in what was scanned.\n");
    } else {
        o.push_str(&format!(
            "\n{} reached the provider\n",
            plural(act.len(), "secret", "secrets")
        ));
    }
    for f in act {
        let routes = f.routes.iter().cloned().collect::<Vec<_>>().join("; ");
        o.push_str(&format!(
            "  {}  fp {}  {}  {}, {}\n",
            f.kind.replace('_', " "),
            f.fp,
            routes,
            plural(f.sessions, "session", "sessions"),
            when(f)
        ));
        o.push_str(&format!("      {}\n", fix_for(f.kind)));
        if let Some(src) = &f.known_source {
            o.push_str(&format!("      It matches a value stored in {src}.\n"));
        }
    }
    if !blocked.is_empty() {
        o.push_str("\nBlocked before sending, local copy only, no action needed\n");
        for f in blocked {
            o.push_str(&format!(
                "  {}  fp {}  {}, {}\n",
                f.kind.replace('_', " "),
                f.fp,
                plural(f.sessions, "session", "sessions"),
                when(f)
            ));
        }
    }
    if !public.is_empty() {
        o.push_str("\nPublic keys, meant to be shared, no action needed\n");
        for f in public {
            o.push_str(&format!(
                "  {}  fp {}  {}\n",
                f.kind.replace('_', " "),
                f.fp,
                plural(f.count, "time", "times")
            ));
        }
    }
    if !ignored.is_empty() {
        let fps: Vec<&str> = ignored.iter().map(|f| f.fp.as_str()).collect();
        o.push_str(&format!(
            "\n{} already ignored (fp {})\n",
            ignored.len(),
            fps.join(", ")
        ));
    }
    o
}

pub fn render_json(r: &ScanResult) -> Value {
    let coverage: Vec<Value> = r
        .coverage
        .iter()
        .map(|(a, c)| match c {
            Coverage::Sessions(n) => {
                json!({"agent": a.label(), "status": "scanned", "sessions": n})
            }
            Coverage::NotFound => json!({"agent": a.label(), "status": "not_found", "sessions": 0}),
            Coverage::Unreadable => {
                json!({"agent": a.label(), "status": "unreadable", "sessions": 0})
            }
        })
        .collect();
    let findings: Vec<Value> = r
        .findings
        .iter()
        .map(|f| {
            json!({
                "kind": f.kind,
                "tier": format!("{:?}", f.tier).to_lowercase(),
                "fp": f.fp,
                "routes": f.routes,
                "sessions": f.sessions,
                "count": f.count,
                "first": f.first.map(|d| d.to_string()),
                "last": f.last.map(|d| d.to_string()),
                "ignored": f.ignored,
                "blocked_only": f.blocked_only(),
                "known_source": f.known_source,
                "fix": fix_for(f.kind),
            })
        })
        .collect();
    json!({
        "since": r.since.map(|d| d.to_string()),
        "coverage": coverage,
        "findings": findings,
        "unreadable_lines": r.unreadable_lines,
        "exit_code": r.exit_code(),
    })
}
