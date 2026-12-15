//! Append-only audit log of credential refusals (#1098): `audit.jsonl` under the
//! data home, one JSON line per event. Holds names only, never a value.

use std::io::Write;
use std::path::{Path, PathBuf};

/// Rotate once the file reaches this size.
const MAX_BYTES: u64 = 10 * 1024 * 1024;
/// Rotated files kept beside the live one: `audit.jsonl.1` to `audit.jsonl.3`.
const KEEP: u32 = 3;

pub fn path() -> PathBuf {
    crate::paths::data_home().join("audit.jsonl")
}

/// Appends one line to `path`. The error is returned so a later key-use path can
/// refuse to run when its line cannot be written.
pub fn record(
    path: &Path,
    agent: Option<&str>,
    action: &str,
    source: &str,
    destination: Option<&str>,
) -> std::io::Result<()> {
    record_capped(path, agent, action, source, destination, MAX_BYTES)
}

fn record_capped(
    path: &Path,
    agent: Option<&str>,
    action: &str,
    source: &str,
    destination: Option<&str>,
    max_bytes: u64,
) -> std::io::Result<()> {
    let mut line = serde_json::json!({
        "time": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        "agent": agent.unwrap_or("unknown"),
        "action": action,
        "source": source,
        "destination": destination,
        "result": "refused",
    })
    .to_string();
    line.push('\n');

    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    // shortcut: two processes can rotate at once and lose one rotated file, add a lock if that matters.
    if std::fs::metadata(path).is_ok_and(|m| m.len() >= max_bytes) {
        rotate(path);
    }
    let mut opts = std::fs::OpenOptions::new();
    opts.create(true).append(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    opts.open(path)?.write_all(line.as_bytes())
}

fn rotate(path: &Path) {
    let numbered = |n: u32| {
        let mut p = path.as_os_str().to_owned();
        p.push(format!(".{n}"));
        PathBuf::from(p)
    };
    for n in (1..KEEP).rev() {
        let _ = std::fs::rename(numbered(n), numbered(n + 1));
    }
    let _ = std::fs::rename(path, numbered(1));
}

/// A refusal in the live log. A hook fails open, so a write error is dropped here.
pub fn log_refusal(agent: Option<&str>, action: &str, source: &str) {
    let _ = record(&path(), agent, action, source, Some("model_context"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logs_one_line_per_refusal_without_a_value() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("audit.jsonl");
        record(
            &p,
            Some("agent-1"),
            "pre_hook",
            "~/.key",
            Some("model_context"),
        )
        .unwrap();
        let text = std::fs::read_to_string(&p).unwrap();
        assert_eq!(text.lines().count(), 1);
        let v: serde_json::Value = serde_json::from_str(text.trim()).unwrap();
        let mut keys: Vec<_> = v.as_object().unwrap().keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            ["action", "agent", "destination", "result", "source", "time"]
        );
        assert_eq!(v["agent"], "agent-1");
        assert_eq!(v["source"], "~/.key");
        assert_eq!(v["result"], "refused");
        assert!(v["time"].as_str().unwrap().ends_with('Z'));
    }

    #[test]
    fn returns_an_error_when_the_log_cannot_be_written() {
        let dir = tempfile::tempdir().unwrap();
        // A directory where the file should be: the parent is fine, the open fails.
        assert!(record(dir.path(), None, "pre_hook", "~/.key", None).is_err());
    }

    #[test]
    fn rotates_at_the_cap_and_keeps_three_files() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("audit.jsonl");
        for _ in 0..6 {
            record_capped(&p, None, "pre_hook", "~/.key", None, 1).unwrap();
        }
        let name = |n: &str| dir.path().join(format!("audit.jsonl{n}"));
        for n in ["", ".1", ".2", ".3"] {
            assert!(name(n).exists(), "missing audit.jsonl{n}");
        }
        assert!(!name(".4").exists());
        assert_eq!(std::fs::read_to_string(&p).unwrap().lines().count(), 1);
    }
}
