//! `doctor`'s credential-masking line per host (#1096). Reports what the host's own
//! config says; it does not turn anything on.
//!
//! Assumed, not confirmed against the hosts' docs (both are experimental):
//! - Claude Code: `sandbox.credentials.mode == "mask"` in settings.json, active only
//!   while `sandbox.enabled` is true.
//! - Codex: `[features] credential_masking = true` in config.toml, active only while
//!   `[features] network_proxy = true`.
//!
//! A file that does not parse reports `unknown`, never `off`.

use serde::Serialize;
use serde_json::Value;
use std::path::Path;

#[derive(Serialize, Debug, PartialEq, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub enum Masking {
    On,
    /// Configured, but what it depends on is off.
    Inactive,
    Off,
    Unknown,
}

impl Masking {
    pub fn label(self) -> &'static str {
        match self {
            Masking::On => "on",
            Masking::Inactive => "configured but inactive",
            Masking::Off => "off",
            Masking::Unknown => "unknown (config did not parse)",
        }
    }
}

#[derive(Serialize, Debug)]
pub struct HostMasking {
    pub host: &'static str,
    pub masking: Masking,
}

/// Pure decision from a parsed config, per host id.
pub fn decide(host_id: &str, config: &Value) -> Masking {
    let flag = |v: Option<&Value>| v.and_then(Value::as_bool).unwrap_or(false);
    let (configured, active) = match host_id {
        "claude" => (
            config
                .pointer("/sandbox/credentials/mode")
                .and_then(Value::as_str)
                == Some("mask"),
            flag(config.pointer("/sandbox/enabled")),
        ),
        _ => (
            flag(config.pointer("/features/credential_masking")),
            flag(config.pointer("/features/network_proxy")),
        ),
    };
    match (configured, active) {
        (false, _) => Masking::Off,
        (true, false) => Masking::Inactive,
        (true, true) => Masking::On,
    }
}

fn read(path: &Path) -> Masking {
    let Ok(text) = std::fs::read_to_string(path) else {
        // No file: the host is on defaults, where masking is off.
        return Masking::Off;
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
    match parsed {
        Some(config) => {
            let id = if path.extension().is_some_and(|e| e == "toml") {
                "codex"
            } else {
                "claude"
            };
            decide(id, &config)
        }
        None => Masking::Unknown,
    }
}

/// One entry per installed host that has a masking setting we can read.
pub fn collect() -> Vec<HostMasking> {
    use crate::agents::AgentIntegration;
    let mut out = Vec::new();
    if crate::agents::ClaudeIntegration.present() {
        out.push(HostMasking {
            host: "Claude Code",
            masking: read(&crate::agents::claude::get_settings_path()),
        });
    }
    let codex = crate::agents::CodexIntegration;
    if codex.present()
        && let Some((path, _)) = codex.mcp_config()
    {
        out.push(HostMasking {
            host: "Codex CLI",
            masking: read(&path),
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

    #[test]
    fn claude_code_states() {
        let on = json!({"sandbox":{"enabled":true,"credentials":{"mode":"mask"}}});
        let inactive = json!({"sandbox":{"credentials":{"mode":"mask"}}});
        let off = json!({"sandbox":{"enabled":true}});
        assert_eq!(decide("claude", &on), Masking::On);
        assert_eq!(decide("claude", &inactive), Masking::Inactive);
        assert_eq!(decide("claude", &off), Masking::Off);
        assert_eq!(decide("claude", &json!({})), Masking::Off);
    }

    #[test]
    fn codex_states() {
        let on = toml_of("[features]\ncredential_masking = true\nnetwork_proxy = true\n");
        let inactive = toml_of("[features]\ncredential_masking = true\n");
        let off = toml_of("[features]\nnetwork_proxy = true\n");
        assert_eq!(decide("codex", &on), Masking::On);
        assert_eq!(decide("codex", &inactive), Masking::Inactive);
        assert_eq!(decide("codex", &off), Masking::Off);
    }

    #[test]
    fn a_missing_file_is_off_and_a_broken_one_is_unknown() {
        let dir = tempfile::tempdir().expect("tempdir");
        assert_eq!(read(&dir.path().join("settings.json")), Masking::Off);
        let bad = dir.path().join("config.toml");
        std::fs::write(&bad, "[features\n").expect("fixture");
        assert_eq!(read(&bad), Masking::Unknown);
        let good = dir.path().join("settings.json");
        std::fs::write(
            &good,
            r#"{"sandbox":{"enabled":true,"credentials":{"mode":"mask"}}}"#,
        )
        .expect("fixture");
        assert_eq!(read(&good), Masking::On);
    }
}
