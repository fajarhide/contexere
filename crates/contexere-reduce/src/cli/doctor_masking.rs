//! `doctor`'s credential-masking line per host (#1096). Reports what the host's own
//! user config says; it does not turn anything on.
//!
//! Sources, checked 2026-12-05:
//! - Claude Code, <https://code.claude.com/docs/en/sandboxing> ("Mask credentials"):
//!   `sandbox.credentials.envVars[]` and `.files[]` entries with `mode: "mask"`,
//!   which need `sandbox.enabled` and either `sandbox.network.tlsTerminate` or
//!   `sandbox.credentials.allowPlaintextInject` (plain HTTP), and are honoured only
//!   from user, managed and `--settings` config, never a project's `.claude/settings*.json`.
//! - Codex, openai/codex `codex-rs/features/src/lib.rs` and `core/config.schema.json`:
//!   `[features] credential_masking = true`, which needs `features.network_proxy`
//!   (a boolean, or a table with `enabled = true`) and is not read from project config.
//!
//! A file that does not parse reports `unknown`, never `off`.
//!
//! Minimum versions (#1230): Claude Code documents 2.1.221 for masking files and no
//! minimum for env vars; Codex's flag first shipped in rust-v0.163.0 (openai/codex
//! #52302 is an ancestor of that tag and not of 0.162.0). The version comes from the
//! host's own `--version`, which is local; an unreadable one changes nothing.

use serde::Serialize;
use serde_json::Value;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::guard::limits::HOST_VERSION_TIMEOUT;

const CLAUDE_FILE_MASK_MIN: (u64, u64, u64) = (2, 1, 221);
const CODEX_MASKING_MIN: (u64, u64, u64) = (0, 163, 0);

#[derive(Serialize, Debug, PartialEq, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub enum Masking {
    On,
    /// Configured, but what it depends on is off.
    Inactive,
    Off,
    Unknown,
    /// The installed host is older than the first version with the setting.
    NotSupported,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct HostMasking {
    pub host: &'static str,
    pub masking: Masking,
    pub detail: String,
}

impl HostMasking {
    pub fn line(&self) -> String {
        let label = match self.masking {
            Masking::On => "on",
            Masking::Inactive => "configured but inactive",
            Masking::Off => "off",
            Masking::Unknown => "unknown",
            Masking::NotSupported => "not supported by this version",
        };
        if self.detail.is_empty() {
            label.to_string()
        } else {
            format!("{label} ({})", self.detail)
        }
    }
}

fn mask_entries(config: &Value) -> usize {
    mask_entries_in(config, &["envVars", "files"])
}

fn mask_entries_in(config: &Value, keys: &[&str]) -> usize {
    keys.iter()
        .filter_map(|k| {
            config
                .pointer(&format!("/sandbox/credentials/{k}"))?
                .as_array()
        })
        .flatten()
        .filter(|e| e.get("mode").and_then(Value::as_str) == Some("mask"))
        .count()
}

/// Claude Code, from the user settings. `project_has_mask` says the current
/// project's own settings carry mask entries, which the host ignores.
pub fn decide_claude(user: &Value, project_has_mask: bool) -> (Masking, String) {
    with_project_note(decide_claude_user(user), project_has_mask)
}

/// Upgrading does not make a project's mask entries count, so this note survives
/// every verdict, the version one included (#1270 review).
fn with_project_note(
    (masking, mut detail): (Masking, String),
    project_has_mask: bool,
) -> (Masking, String) {
    if project_has_mask {
        if !detail.is_empty() {
            detail.push_str(", ");
        }
        detail.push_str(
            "mask entries in this project's .claude/settings are ignored, move them to user settings",
        );
    }
    (masking, detail)
}

fn decide_claude_user(user: &Value) -> (Masking, String) {
    let entries = mask_entries(user);
    if entries == 0 {
        return (Masking::Off, String::new());
    }
    let mut missing = Vec::new();
    if user.pointer("/sandbox/enabled").and_then(Value::as_bool) != Some(true) {
        missing.push("sandbox.enabled is not true");
    }
    let plaintext = user
        .pointer("/sandbox/credentials/allowPlaintextInject")
        .and_then(Value::as_bool)
        == Some(true);
    if user.pointer("/sandbox/network/tlsTerminate").is_none() && !plaintext {
        missing.push(
            "sandbox.network.tlsTerminate is missing (or allowPlaintextInject for plain HTTP)",
        );
    }
    let plural = if entries == 1 { "entry" } else { "entries" };
    if missing.is_empty() {
        (Masking::On, format!("{entries} mask {plural}"))
    } else {
        (
            Masking::Inactive,
            format!("{entries} mask {plural}, {}", missing.join(", ")),
        )
    }
}

/// Codex, from the user `config.toml` as JSON.
pub fn decide_codex(config: &Value) -> (Masking, String) {
    if config
        .pointer("/features/credential_masking")
        .and_then(Value::as_bool)
        != Some(true)
    {
        return (Masking::Off, String::new());
    }
    let proxy = config.pointer("/features/network_proxy");
    let proxy_on = proxy.and_then(Value::as_bool).unwrap_or(false)
        || proxy
            .and_then(|p| p.get("enabled"))
            .and_then(Value::as_bool)
            == Some(true);
    if proxy_on {
        (
            Masking::On,
            "proxy secret actions and sandbox not checked".to_string(),
        )
    } else {
        (
            Masking::Inactive,
            "features.network_proxy is not enabled".to_string(),
        )
    }
}

/// The first `x.y.z` in a `--version` line: `2.1.221 (Claude Code)`, `codex-cli 0.163.0`.
fn semver(text: &str) -> Option<(u64, u64, u64)> {
    text.split_whitespace().find_map(|w| {
        let mut p = w.trim_start_matches('v').split('.');
        let major = p.next()?.parse().ok()?;
        let minor = p.next()?.parse().ok()?;
        let patch = p
            .next()?
            .split(|c: char| !c.is_ascii_digit())
            .next()?
            .parse()
            .ok()?;
        Some((major, minor, patch))
    })
}

fn older_than(version: Option<&str>, min: (u64, u64, u64)) -> Option<(u64, u64, u64)> {
    version.and_then(semver).filter(|v| *v < min)
}

fn dotted((a, b, c): (u64, u64, u64)) -> String {
    format!("{a}.{b}.{c}")
}

/// Masked files need 2.1.221; an older Claude Code with only env var entries keeps
/// its verdict, since no minimum is documented for those.
pub fn limit_claude(
    decided: (Masking, String),
    files_masked: usize,
    version: Option<&str>,
) -> (Masking, String) {
    match older_than(version, CLAUDE_FILE_MASK_MIN) {
        Some(found) if files_masked > 0 => (
            Masking::NotSupported,
            format!(
                "masked files need Claude Code {}, found {}",
                dotted(CLAUDE_FILE_MASK_MIN),
                dotted(found)
            ),
        ),
        _ => decided,
    }
}

/// Codex below 0.163.0 has no `credential_masking` flag, so off means cannot.
pub fn limit_codex(decided: (Masking, String), version: Option<&str>) -> (Masking, String) {
    match older_than(version, CODEX_MASKING_MIN) {
        Some(found) => (
            Masking::NotSupported,
            format!(
                "credential_masking arrived in Codex {}, found {}",
                dotted(CODEX_MASKING_MIN),
                dotted(found)
            ),
        ),
        None => decided,
    }
}

/// The host's own `--version` output, or `None` when it cannot be run.
fn installed_version(bin: &str) -> Option<String> {
    let mut cmd = Command::new(bin);
    cmd.arg("--version");
    stdout_within(&mut cmd, HOST_VERSION_TIMEOUT)
}

/// A host that hangs must not hold up `doctor`: past the deadline the child is killed
/// and the answer is `None`, as if the version could not be read.
fn stdout_within(cmd: &mut Command, timeout: Duration) -> Option<String> {
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let deadline = Instant::now() + timeout;
    let status = loop {
        if let Some(status) = child.try_wait().ok()? {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let mut out = String::new();
    child.stdout.take()?.read_to_string(&mut out).ok()?;
    status.success().then_some(out)
}

/// `None` when the file is absent (host on defaults); `Some(Err)` when it does not parse.
fn parse(path: &Path) -> Option<Result<Value, ()>> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
        // Unreadable is not off: the settings were never seen.
        Err(_) => return Some(Err(())),
    };
    let parsed = if path.extension().is_some_and(|e| e == "toml") {
        toml::from_str::<toml::Value>(&text)
            .ok()
            .and_then(|v| serde_json::to_value(v).ok())
    } else {
        serde_json::from_str(&text)
            .or_else(|_| serde_json::from_str(&crate::agents::plain_json(&text)))
            .ok()
    };
    Some(parsed.ok_or(()))
}

fn claude_at(settings: &Path, project_dir: &Path, version: Option<&str>) -> (Masking, String) {
    let project_has_mask = ["settings.json", "settings.local.json"].iter().any(|f| {
        matches!(parse(&project_dir.join(".claude").join(f)), Some(Ok(v)) if mask_entries(&v) > 0)
    });
    match parse(settings) {
        None => decide_claude(&Value::Null, project_has_mask),
        Some(Ok(v)) => with_project_note(
            limit_claude(
                decide_claude_user(&v),
                mask_entries_in(&v, &["files"]),
                version,
            ),
            project_has_mask,
        ),
        Some(Err(())) => (
            Masking::Unknown,
            "settings could not be read or parsed".to_string(),
        ),
    }
}

fn codex_at(config: &Path, version: Option<&str>) -> (Masking, String) {
    match parse(config) {
        None => limit_codex(decide_codex(&Value::Null), version),
        Some(Ok(v)) => limit_codex(decide_codex(&v), version),
        Some(Err(())) => (
            Masking::Unknown,
            "config could not be read or parsed".to_string(),
        ),
    }
}

/// One entry per installed host that has a masking setting we can read.
pub fn collect() -> Vec<HostMasking> {
    use crate::agents::AgentIntegration;
    let mut out = Vec::new();
    if crate::agents::ClaudeIntegration.present() {
        let cwd = std::env::current_dir().unwrap_or_default();
        let (masking, detail) = claude_at(
            &crate::agents::claude::get_settings_path(),
            &cwd,
            installed_version("claude").as_deref(),
        );
        out.push(HostMasking {
            host: "Claude Code",
            masking,
            detail,
        });
    }
    let codex = crate::agents::CodexIntegration;
    if codex.present()
        && let Some((path, _)) = codex.mcp_config()
    {
        let (masking, detail) = codex_at(&path, installed_version("codex").as_deref());
        out.push(HostMasking {
            host: "Codex CLI",
            masking,
            detail,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn toml_of(text: &str) -> Value {
        serde_json::to_value(toml::from_str::<toml::Value>(text).expect("fixture")).expect("json")
    }

    fn mask_env() -> Value {
        json!([{"name":"SOME_VAR","mode":"mask"}])
    }

    fn write(dir: &Path, name: &str, text: &str) -> std::path::PathBuf {
        let f = dir.join(name);
        std::fs::write(&f, text).expect("fixture");
        f
    }

    #[test]
    fn reports_claude_masking_on_with_sandbox_tls_and_mask_entries() {
        let user = json!({"sandbox":{"enabled":true,"credentials":{"envVars":mask_env(),
            "files":[{"path":"~/x","mode":"deny"},{"path":"~/y","mode":"mask"}]},
            "network":{"tlsTerminate":{}}}});
        assert_eq!(
            decide_claude(&user, false),
            (Masking::On, "2 mask entries".to_string())
        );
    }

    #[test]
    fn reports_claude_masking_inactive_without_the_sandbox() {
        let user =
            json!({"sandbox":{"credentials":{"envVars":mask_env()},"network":{"tlsTerminate":{}}}});
        let (m, d) = decide_claude(&user, false);
        assert_eq!(m, Masking::Inactive);
        assert!(
            d.contains("sandbox.enabled") && !d.contains("tlsTerminate"),
            "{d}"
        );
    }

    #[test]
    fn reports_claude_masking_inactive_without_tls_terminate() {
        let user = json!({"sandbox":{"enabled":true,"credentials":{"envVars":mask_env()}}});
        let (m, d) = decide_claude(&user, false);
        assert_eq!(m, Masking::Inactive);
        assert!(
            d.contains("sandbox.network.tlsTerminate") && !d.contains("sandbox.enabled"),
            "{d}"
        );
    }

    #[test]
    fn refuses_a_top_level_tls_terminate_as_active() {
        let user = json!({"sandbox":{"enabled":true,"credentials":{"envVars":mask_env()}},
            "network":{"tlsTerminate":{}}});
        assert_eq!(decide_claude(&user, false).0, Masking::Inactive);
    }

    #[test]
    fn reports_claude_masking_on_with_plaintext_inject_and_no_tls_terminate() {
        let user = json!({"sandbox":{"enabled":true,
            "credentials":{"envVars":mask_env(),"allowPlaintextInject":true}}});
        assert_eq!(
            decide_claude(&user, false),
            (Masking::On, "1 mask entry".to_string())
        );
    }

    #[test]
    fn reports_claude_masking_off_for_deny_only_entries() {
        let deny = json!({"sandbox":{"enabled":true,"credentials":{"envVars":[{"name":"A","mode":"deny"}]}}});
        assert_eq!(decide_claude(&deny, false), (Masking::Off, String::new()));
    }

    #[test]
    fn reports_claude_masking_off_for_empty_settings() {
        assert_eq!(decide_claude(&Value::Null, false).0, Masking::Off);
    }

    #[test]
    fn flags_an_ignored_project_mask_when_user_masking_is_on() {
        let user = json!({"sandbox":{"enabled":true,"credentials":{"envVars":mask_env()},
            "network":{"tlsTerminate":{}}}});
        let (m, d) = decide_claude(&user, true);
        assert_eq!(m, Masking::On);
        assert!(
            d.starts_with("1 mask entry") && d.contains("ignored"),
            "{d}"
        );
    }

    #[test]
    fn reports_claude_project_settings_as_ignored() {
        let dir = tempfile::tempdir().expect("tempdir");
        let proj = dir.path().join(".claude");
        std::fs::create_dir(&proj).expect("dir");
        write(
            &proj,
            "settings.json",
            r#"{"sandbox":{"enabled":true,"credentials":{"envVars":[{"name":"A","mode":"mask"}]}}}"#,
        );
        let (m, d) = claude_at(&dir.path().join("absent.json"), dir.path(), None);
        assert_eq!(m, Masking::Off);
        assert!(d.contains("ignored"), "{d}");
    }

    #[test]
    fn reports_claude_masking_unknown_for_unparseable_settings() {
        let dir = tempfile::tempdir().expect("tempdir");
        let f = write(dir.path(), "settings.json", "{ nope");
        assert_eq!(claude_at(&f, dir.path(), None).0, Masking::Unknown);
    }

    #[test]
    fn reports_claude_masking_unknown_not_off_for_unreadable_settings() {
        let dir = tempfile::tempdir().expect("tempdir");
        // A directory where the file should be: readable as a path, not as text.
        let f = dir.path().join("settings.json");
        std::fs::create_dir(&f).expect("dir");
        assert_eq!(claude_at(&f, dir.path(), None).0, Masking::Unknown);
    }

    #[test]
    fn reports_codex_masking_on_with_a_boolean_proxy() {
        let c = toml_of("[features]\ncredential_masking = true\nnetwork_proxy = true\n");
        assert_eq!(decide_codex(&c).0, Masking::On);
    }

    #[test]
    fn reports_codex_masking_on_with_a_table_proxy() {
        let c = toml_of(
            "[features]\ncredential_masking = true\n[features.network_proxy]\nenabled = true\n",
        );
        assert_eq!(decide_codex(&c).0, Masking::On);
    }

    #[test]
    fn reports_codex_masking_inactive_with_a_disabled_table_proxy() {
        let c = toml_of(
            "[features]\ncredential_masking = true\n[features.network_proxy]\nenabled = false\n",
        );
        assert_eq!(decide_codex(&c).0, Masking::Inactive);
    }

    #[test]
    fn reports_codex_masking_inactive_without_a_proxy() {
        let c = toml_of("[features]\ncredential_masking = true\n");
        assert_eq!(decide_codex(&c).0, Masking::Inactive);
    }

    #[test]
    fn reports_codex_masking_off_when_only_the_proxy_is_on() {
        let c = toml_of("[features]\nnetwork_proxy = true\n");
        assert_eq!(decide_codex(&c).0, Masking::Off);
    }

    #[test]
    fn ignores_codex_top_level_keys() {
        let c = toml_of("network_proxy = true\ncredential_masking = true\n");
        assert_eq!(decide_codex(&c).0, Masking::Off);
    }

    #[test]
    fn reports_codex_masking_off_for_a_missing_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        assert_eq!(
            codex_at(&dir.path().join("config.toml"), None).0,
            Masking::Off
        );
    }

    #[test]
    fn reports_codex_masking_unknown_for_a_broken_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let bad = write(dir.path(), "config.toml", "[features\n");
        assert_eq!(codex_at(&bad, None).0, Masking::Unknown);
    }

    #[test]
    fn reports_claude_file_masking_not_supported_below_2_1_221() {
        let on = (Masking::On, "1 mask entry".to_string());
        let (m, d) = limit_claude(on.clone(), 1, Some("2.1.220 (Claude Code)"));
        assert_eq!(m, Masking::NotSupported);
        assert_eq!(d, "masked files need Claude Code 2.1.221, found 2.1.220");
        assert_eq!(
            limit_claude(on.clone(), 1, Some("2.1.221 (Claude Code)")),
            on
        );
        // Env var masking has no documented minimum, and an unreadable version is no evidence.
        assert_eq!(limit_claude(on.clone(), 0, Some("2.0.1 (Claude Code)")), on);
        assert_eq!(limit_claude(on.clone(), 1, None), on);
        assert_eq!(limit_claude(on.clone(), 1, Some("garbage")), on);
    }

    #[test]
    fn reports_codex_masking_not_supported_below_0_163_0() {
        let off = (Masking::Off, String::new());
        let (m, d) = limit_codex(off.clone(), Some("codex-cli 0.162.0"));
        assert_eq!(m, Masking::NotSupported);
        assert_eq!(
            d,
            "credential_masking arrived in Codex 0.163.0, found 0.162.0"
        );
        assert_eq!(limit_codex(off.clone(), Some("codex-cli 0.163.0")), off);
        assert_eq!(limit_codex(off.clone(), None), off);
        assert_eq!(
            HostMasking {
                host: "Codex CLI",
                masking: m,
                detail: d
            }
            .line(),
            "not supported by this version (credential_masking arrived in Codex 0.163.0, found 0.162.0)"
        );
    }

    #[test]
    fn keeps_the_project_note_beside_the_version_verdict() {
        let dir = tempfile::tempdir().expect("tmp");
        let settings = write(
            dir.path(),
            "user.json",
            r#"{"sandbox":{"enabled":true,"credentials":{"files":[{"path":"~/.k","mode":"mask"}]},"network":{"tlsTerminate":{}}}}"#,
        );
        std::fs::create_dir_all(dir.path().join(".claude")).expect("dir");
        write(
            &dir.path().join(".claude"),
            "settings.json",
            r#"{"sandbox":{"credentials":{"envVars":[{"name":"X","mode":"mask"}]}}}"#,
        );
        let (m, d) = claude_at(&settings, dir.path(), Some("2.1.0 (Claude Code)"));
        assert_eq!(m, Masking::NotSupported);
        assert!(d.contains("found 2.1.0"), "{d}");
        assert!(d.contains("are ignored"), "{d}");
    }

    #[cfg(unix)]
    #[test]
    fn gives_up_on_a_host_that_hangs() {
        let started = Instant::now();
        let mut cmd = Command::new("sh");
        cmd.args(["-c", "sleep 5"]);
        assert_eq!(stdout_within(&mut cmd, Duration::from_millis(100)), None);
        assert!(started.elapsed() < Duration::from_secs(2));
        let mut cmd = Command::new("sh");
        cmd.args(["-c", "echo 2.1.221"]);
        assert_eq!(
            stdout_within(&mut cmd, Duration::from_secs(5)).as_deref(),
            Some("2.1.221\n")
        );
    }
}
