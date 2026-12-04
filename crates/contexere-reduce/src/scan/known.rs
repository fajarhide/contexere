//! Values read from this machine's credential sources, kept as SHA-256 digests only.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use walkdir::WalkDir;

use super::detect::{is_fixture_path, is_plain_value};
use crate::guard::config::{IgnoreEntry, ScanConfig};

const HOME_SOURCES: [&str; 4] = [
    ".npmrc",
    ".aws/credentials",
    ".config/gh/hosts.yml",
    ".docker/config.json",
];
const SKIP_DIRS: [&str; 6] = [
    "node_modules",
    ".git",
    "vendor",
    ".venv",
    "venv",
    "__pycache__",
];
const TEMPLATE_SUFFIXES: [&str; 4] = [".example", ".sample", ".template", ".dist"];

/// Digest of each known value mapped to the source it came from; never the value itself.
pub struct Known {
    hashes: HashMap<String, String>,
    lengths: HashSet<usize>,
}

impl fmt::Debug for Known {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Known({} values)", self.hashes.len())
    }
}

fn digest(value: &str) -> String {
    Sha256::digest(value.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

impl Known {
    pub fn empty() -> Self {
        Known {
            hashes: HashMap::new(),
            lengths: HashSet::new(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.hashes.is_empty()
    }

    /// The source a known value came from (`~/.npmrc`, or the env file's path), when `value` is one.
    pub fn contains(&self, value: &str) -> Option<&str> {
        // The length gate keeps the common case free of hashing.
        if self.hashes.is_empty() || !self.lengths.contains(&value.len()) {
            return None;
        }
        self.hashes.get(&digest(value)).map(String::as_str)
    }
}

fn expand(root: &str, home: &Path) -> PathBuf {
    match root.strip_prefix("~/") {
        Some(rest) => home.join(rest),
        None if root == "~" => home.to_path_buf(),
        None => PathBuf::from(root),
    }
}

fn label(path: &Path, home: &Path) -> String {
    match path.strip_prefix(home) {
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    }
}

/// The cwd plus common project dirs; a cwd of home or above would walk the whole home tree.
fn default_roots(cwd: Option<PathBuf>, home: &Path) -> Vec<PathBuf> {
    cwd.into_iter()
        .filter(|c| !home.starts_with(c))
        .chain(["project", "code", "src"].map(|d| home.join(d)))
        .collect()
}

/// Env files under the configured roots plus the fixed home sources, sorted and deduplicated.
fn known_sources(cfg: &ScanConfig, home: &Path) -> Vec<PathBuf> {
    let roots: Vec<PathBuf> = if cfg.known_sources.is_empty() {
        default_roots(std::env::current_dir().ok(), home)
    } else {
        cfg.known_sources.iter().map(|r| expand(r, home)).collect()
    };
    let mut found = Vec::new();
    for root in roots {
        // Depth 5: a file in a directory four levels below the root, as os.walk's cutoff allows.
        let walk = WalkDir::new(&root)
            .max_depth(5)
            .into_iter()
            .filter_entry(|e| {
                e.depth() == 0
                    || !(e.file_type().is_dir()
                        && SKIP_DIRS.contains(&e.file_name().to_string_lossy().as_ref()))
            });
        for e in walk.filter_map(Result::ok).filter(|e| e.path().is_file()) {
            let name = e.file_name().to_string_lossy();
            if (name == ".env" || name.starts_with(".env."))
                && !is_fixture_path(&e.path().to_string_lossy())
            {
                found.push(e.path().to_path_buf());
            }
        }
    }
    found.extend(
        HOME_SOURCES
            .iter()
            .map(|s| home.join(s))
            .filter(|p| p.is_file()),
    );
    found.sort();
    found.dedup();
    found
}

/// (name, value) for each assignment in an env or config file; nothing when it cannot be read.
fn pairs(path: &Path) -> Vec<(String, String)> {
    let Ok(bytes) = std::fs::read(path) else {
        return Vec::new();
    };
    let quotes = ['"', '\''];
    String::from_utf8_lossy(&bytes)
        .lines()
        .filter_map(|line| {
            let line = line.trim_start();
            let line = line
                .strip_prefix("export")
                .filter(|r| r.starts_with(char::is_whitespace))
                .unwrap_or(line)
                .trim();
            let cut = [line.find('='), line.find(": ")]
                .into_iter()
                .flatten()
                .filter(|&i| i > 0)
                .min()?;
            if line.starts_with('#') {
                return None;
            }
            // `cut` is the byte index of an ASCII separator, so both halves are valid str.
            let (head, val) = line.split_at(cut + 1);
            let name = head
                .strip_suffix(['=', ':'])
                .unwrap_or(head)
                .trim()
                .trim_matches(quotes)
                .to_string();
            let val = val.trim().trim_end_matches(',').trim().trim_matches(quotes);
            (!val.is_empty()).then(|| (name, val.to_string()))
        })
        .collect()
}

/// The shared templates beside an env file (`.env.example` and the like).
fn templates(path: &Path) -> Vec<PathBuf> {
    let dir = path.parent().unwrap_or(Path::new(""));
    let base = path
        .file_name()
        .map(|b| b.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut names: Vec<String> = TEMPLATE_SUFFIXES
        .iter()
        .flat_map(|s| [format!(".env{s}"), format!("{base}{s}")])
        .collect();
    names.sort();
    names.dedup();
    names
        .into_iter()
        .map(|n| dir.join(n))
        .filter(|p| p.is_file())
        .collect()
}

/// The secret-looking values in one source file.
fn source_values(path: &Path) -> Vec<String> {
    // A value the template also holds was written to be shared, so it is a default, not a secret.
    let shared: HashSet<String> = templates(path)
        .iter()
        .flat_map(|t| pairs(t))
        .map(|(_, v)| v)
        .collect();
    pairs(path)
        .into_iter()
        .filter(|(name, val)| {
            !(shared.contains(val) || val.len() < 16 || is_plain_value(name, val))
        })
        .map(|(_, v)| v)
        .collect()
}

pub fn load_known(cfg: &ScanConfig, home: &Path) -> Known {
    let mut known = Known::empty();
    for path in known_sources(cfg, home) {
        let src = label(&path, home);
        for val in source_values(&path) {
            known.lengths.insert(val.len());
            known.hashes.insert(digest(&val), src.clone());
        }
    }
    known
}

/// Fingerprints ignored in no-leaky's own config, so one list serves both tools.
pub fn no_leaky_ignores(home: &Path) -> Vec<IgnoreEntry> {
    let text =
        std::fs::read_to_string(home.join(".config/no-leaky/config.json")).unwrap_or_default();
    let list = serde_json::from_str::<serde_json::Value>(&text)
        .ok()
        .and_then(|v| v.get("ignore").cloned());
    let str_of =
        |v: &serde_json::Value, k: &str| v.get(k).and_then(|x| x.as_str()).map(String::from);
    list.and_then(|l| l.as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(|e| match e.as_str() {
            Some(fp) => Some(IgnoreEntry {
                fp: fp.into(),
                date: None,
                note: None,
            }),
            None => Some(IgnoreEntry {
                fp: str_of(e, "fp")?,
                date: str_of(e, "date"),
                note: str_of(e, "note").or_else(|| str_of(e, "reason")),
            }),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// A key-shaped value built at runtime so no literal is in the source.
    fn fake(seed: u8) -> String {
        (0..24)
            .map(|i| char::from(b'a' + (i * 7 + seed) % 26))
            .chain(format!("{seed}Q9z").chars())
            .collect()
    }

    fn cfg_for(dir: &Path) -> ScanConfig {
        ScanConfig {
            ignore: vec![],
            known_sources: vec![dir.display().to_string()],
        }
    }

    #[test]
    fn default_roots_skip_a_cwd_that_is_home_or_above() {
        let home = Path::new("/h/u");
        for cwd in ["/h/u", "/h", "/"] {
            assert_eq!(default_roots(Some(cwd.into()), home).len(), 3, "{cwd}");
        }
        let r = default_roots(Some("/h/u/work".into()), home);
        assert_eq!(r.len(), 4);
        assert_eq!(r[0], Path::new("/h/u/work"));
    }

    #[test]
    #[cfg(unix)]
    fn follows_a_symlinked_env_file() {
        let home = tempfile::tempdir().unwrap();
        let val = fake(12);
        let real = home.path().join("elsewhere.txt");
        fs::write(&real, format!("SOME_KEY={val}\n")).unwrap();
        let proj = home.path().join("proj");
        fs::create_dir(&proj).unwrap();
        std::os::unix::fs::symlink(&real, proj.join(".env")).unwrap();
        let known = load_known(&cfg_for(&proj), home.path());
        assert!(known.contains(&val).is_some());
    }

    #[test]
    fn reads_home_sources() {
        let home = tempfile::tempdir().unwrap();
        let (tok, key) = (fake(1), fake(2));
        fs::write(
            home.path().join(".npmrc"),
            format!("//registry.test/:_authToken={tok}\n"),
        )
        .unwrap();
        fs::create_dir(home.path().join(".aws")).unwrap();
        fs::write(
            home.path().join(".aws/credentials"),
            format!("[default]\naws_secret_access_key = {key}\n"),
        )
        .unwrap();
        let known = load_known(&cfg_for(&home.path().join("none")), home.path());
        assert_eq!(known.contains(&tok), Some("~/.npmrc"));
        assert_eq!(known.contains(&key), Some("~/.aws/credentials"));
        assert_eq!(known.contains(&fake(3)), None);
    }

    #[test]
    fn reads_env_pairs_but_not_templates() {
        let home = tempfile::tempdir().unwrap();
        let proj = home.path().join("proj");
        fs::create_dir_all(proj.join("node_modules/x")).unwrap();
        for d in [".git", "vendor", ".venv"] {
            fs::create_dir_all(proj.join(d)).unwrap();
            fs::write(proj.join(d).join(".env"), format!("A_TOKEN={}\n", fake(9))).unwrap();
        }
        fs::write(
            proj.join("node_modules/x/.env"),
            format!("A_TOKEN={}\n", fake(8)),
        )
        .unwrap();
        let (real, shared, quoted) = (fake(4), fake(5), fake(6));
        fs::write(
            proj.join(".env"),
            format!("export API_KEY={real}\nSHARED_KEY={shared}\nQ_TOKEN=\"{quoted}\"\n"),
        )
        .unwrap();
        fs::write(
            proj.join(".env.example"),
            format!("SHARED_KEY={shared}\nAPI_KEY=changeme\n"),
        )
        .unwrap();
        let known = load_known(&cfg_for(&proj), home.path());
        assert!(known.contains(&real).is_some());
        assert!(known.contains(&quoted).is_some());
        assert_eq!(known.contains(&shared), None);
        for seed in [8, 9] {
            assert_eq!(known.contains(&fake(seed)), None);
        }
        let ex = tempfile::tempdir().unwrap();
        fs::write(
            ex.path().join(".env.example"),
            format!("A_TOKEN={}\n", fake(7)),
        )
        .unwrap();
        assert!(load_known(&cfg_for(ex.path()), home.path()).is_empty());
    }

    #[test]
    fn known_stores_hashes_only() {
        let home = tempfile::tempdir().unwrap();
        let val = fake(11);
        fs::write(home.path().join(".env"), format!("SOME_KEY={val}\n")).unwrap();
        let known = load_known(&cfg_for(home.path()), home.path());
        assert!(known.contains(&val).is_some());
        assert!(!format!("{known:?}").contains(&val));
        assert!(known.hashes.keys().all(|h| h.len() == 64 && *h != val));
    }

    #[test]
    fn empty_known_hashes_nothing() {
        let known = Known::empty();
        assert!(known.is_empty());
        assert_eq!(known.contains(&fake(1)), None);
    }

    #[test]
    fn imports_no_leaky_ignores() {
        let home = tempfile::tempdir().unwrap();
        assert!(no_leaky_ignores(home.path()).is_empty());
        fs::create_dir_all(home.path().join(".config/no-leaky")).unwrap();
        let cfg = r#"{"ignore": ["aaaa1111", {"fp": "bbbb2222", "date": "2026-11-10", "reason": "rotated"}]}"#;
        fs::write(home.path().join(".config/no-leaky/config.json"), cfg).unwrap();
        let got = no_leaky_ignores(home.path());
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].fp, "aaaa1111");
        assert_eq!(
            (got[1].date.as_deref(), got[1].note.as_deref()),
            (Some("2026-11-10"), Some("rotated"))
        );
    }
}
