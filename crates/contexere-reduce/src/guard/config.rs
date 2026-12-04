use crate::paths;
use serde::Deserialize;
use std::fs;

#[derive(Debug, Deserialize, Default, Clone, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum DistillationMode {
    Debug,
    #[serde(alias = "conservative")]
    Conservative,
    #[default]
    Balanced,
    Efficient,
    #[serde(alias = "aggressive")]
    Aggressive,
    Auto,
}

#[derive(Debug, Deserialize, Default, Clone)]
pub struct AgentConfig {
    #[serde(alias = "aggressiveness")]
    pub mode: Option<DistillationMode>,
    pub enable_readfile_distillation: Option<bool>,
    pub enable_grep_distillation: Option<bool>,
    pub enable_webfetch_distillation: Option<bool>,
    pub pinned_files: Option<Vec<String>>,
}

impl AgentConfig {
    pub fn route_thresholds(&self) -> (f32, f32) {
        let mode = self.mode.clone().unwrap_or(DistillationMode::Balanced);
        match mode {
            DistillationMode::Debug => (0.90, 0.50),
            DistillationMode::Conservative => (0.75, 0.40),
            DistillationMode::Efficient | DistillationMode::Aggressive => (0.60, 0.20),
            DistillationMode::Balanced | DistillationMode::Auto => (0.70, 0.30),
        }
    }

    pub fn readfile_enabled(&self) -> bool {
        self.enable_readfile_distillation.unwrap_or(true)
    }

    pub fn grep_enabled(&self) -> bool {
        self.enable_grep_distillation.unwrap_or(true)
    }

    pub fn webfetch_enabled(&self) -> bool {
        self.enable_webfetch_distillation.unwrap_or(true)
    }

    pub fn pinned_files(&self) -> Vec<String> {
        self.pinned_files.clone().unwrap_or_else(|| {
            vec![
                "AGENTS.md".to_string(),
                "CLAUDE.md".to_string(),
                ".cursorrules".to_string(),
                ".omni/CONTEXT.md".to_string(),
            ]
        })
    }
}

#[derive(Debug, Deserialize, Default)]
pub struct OmniConfig {
    pub global: Option<AgentConfig>,
    pub agents: Option<std::collections::HashMap<String, AgentConfig>>,
    /// Kept raw: `contexere scan` parses it, so a typo here cannot reset the hooks' config.
    pub scan: Option<toml::Value>,
}

#[derive(Debug, Deserialize, Default)]
pub struct ScanConfig {
    #[serde(default)]
    pub ignore: Vec<IgnoreEntry>,
    #[serde(default)]
    pub known_sources: Vec<String>,
}

impl ScanConfig {
    pub fn from_value(v: toml::Value) -> Result<Self, String> {
        v.try_into()
            .map_err(|e: toml::de::Error| e.message().to_string())
    }
}

/// A fingerprint the owner has accepted, optionally with when and why.
#[derive(Debug, Deserialize, Clone)]
#[serde(from = "RawIgnore")]
pub struct IgnoreEntry {
    pub fp: String,
    pub date: Option<String>,
    pub note: Option<String>,
}

/// `"fp"` alone (no-leaky's form) or a table; `date` may be a string or a native TOML date.
#[derive(Deserialize)]
#[serde(untagged)]
enum RawIgnore {
    Fp(String),
    Full {
        fp: String,
        date: Option<toml::Value>,
        note: Option<String>,
    },
}

impl From<RawIgnore> for IgnoreEntry {
    fn from(r: RawIgnore) -> Self {
        match r {
            RawIgnore::Fp(fp) => IgnoreEntry {
                fp,
                date: None,
                note: None,
            },
            RawIgnore::Full { fp, date, note } => IgnoreEntry {
                fp,
                date: date.map(|d| match d {
                    toml::Value::String(s) => s,
                    other => other.to_string(),
                }),
                note,
            },
        }
    }
}

impl OmniConfig {
    pub fn for_agent(&self, agent_id: &str) -> AgentConfig {
        // Priority: explicit per-agent config > Hermes defaults > global > generic defaults
        if let Some(agent_cfg) = self.agents.as_ref().and_then(|a| a.get(agent_id)) {
            return agent_cfg.clone();
        }

        // Hermes-optimized defaults when no explicit config exists
        if crate::agents::hermes::is_hermes_agent(agent_id) {
            return self
                .global
                .clone()
                .unwrap_or_else(crate::agents::hermes::hermes_default_config);
        }

        self.global.clone().unwrap_or_default()
    }
}

pub fn load_config() -> OmniConfig {
    let path = paths::omni_home().join("config.toml");

    if !path.exists() {
        return OmniConfig::default();
    }

    let content = match fs::read_to_string(path) {
        Ok(c) => c,
        Err(_) => return OmniConfig::default(),
    };

    toml::from_str(&content).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_distillation_mode_with_backward_compatibility() {
        let toml_str = r#"
            [global]
            mode = "efficient"
        "#;
        let config: OmniConfig = toml::from_str(toml_str).unwrap();
        assert_eq!(
            config.global.unwrap().mode,
            Some(DistillationMode::Efficient)
        );

        let toml_str2 = r#"
            [global]
            aggressiveness = "conservative"
        "#;
        let config2: OmniConfig = toml::from_str(toml_str2).unwrap();
        assert_eq!(
            config2.global.unwrap().mode,
            Some(DistillationMode::Conservative)
        );

        let toml_str3 = r#"
            [global]
            aggressiveness = "aggressive"
        "#;
        let config3: OmniConfig = toml::from_str(toml_str3).unwrap();
        assert_eq!(
            config3.global.unwrap().mode,
            Some(DistillationMode::Aggressive)
        );
    }

    #[test]
    fn computes_correct_route_thresholds() {
        let mut cfg = AgentConfig {
            mode: Some(DistillationMode::Debug),
            ..Default::default()
        };
        assert_eq!(cfg.route_thresholds(), (0.90, 0.50));

        cfg.mode = Some(DistillationMode::Aggressive);
        assert_eq!(cfg.route_thresholds(), (0.60, 0.20));

        cfg.mode = Some(DistillationMode::Efficient);
        assert_eq!(cfg.route_thresholds(), (0.60, 0.20));

        cfg.mode = None;
        assert_eq!(cfg.route_thresholds(), (0.70, 0.30));
    }

    fn scan_of(toml_text: &str) -> Result<ScanConfig, String> {
        let cfg: OmniConfig = toml::from_str(toml_text).unwrap();
        ScanConfig::from_value(cfg.scan.unwrap())
    }

    #[test]
    fn parses_scan_section() {
        let scan = scan_of(
            "[scan]\nknown_sources = [\"~/work\"]\n[[scan.ignore]]\nfp = \"aaaa1111\"\ndate = \"2026-12-01\"\n[[scan.ignore]]\nfp = \"bbbb2222\"\nnote = \"rotated\"\n",
        )
        .unwrap();
        assert_eq!(scan.known_sources, ["~/work"]);
        assert_eq!(scan.ignore.len(), 2);
        assert_eq!(scan.ignore[1].note.as_deref(), Some("rotated"));
        assert!(toml::from_str::<OmniConfig>("").unwrap().scan.is_none());
    }

    #[test]
    fn scan_date_and_plain_fp_forms() {
        let scan =
            scan_of("[scan]\nignore = [\"cccc3333\", { fp = \"dddd4444\", date = 2026-12-04 }]\n")
                .unwrap();
        assert_eq!(scan.ignore[0].fp, "cccc3333");
        assert_eq!(scan.ignore[1].date.as_deref(), Some("2026-12-04"));
    }

    #[test]
    fn malformed_scan_leaves_the_other_fields() {
        let cfg: OmniConfig =
            toml::from_str("[global]\nmode = \"aggressive\"\n[scan]\nignore = 5\n").unwrap();
        assert!(cfg.global.is_some());
        assert!(ScanConfig::from_value(cfg.scan.unwrap()).is_err());
    }
}
