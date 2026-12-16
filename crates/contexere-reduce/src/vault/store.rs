//! Keys at rest: one `<name>.age` file per key, encrypted to the machine identity,
//! and an `index.json` of names and notes that never holds a value.
//!
//! Writers hold `.index.lock`, not the identity's `.lock`: flock on two descriptors
//! of one file conflicts within a process on Linux, so nesting them would deadlock.

use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use age::x25519::Identity;
use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};

use super::identity::{load_in, load_or_create_in, vault_dir};

const INDEX: &str = "index.json";
const LOCK: &str = ".index.lock";
const USED: &str = "used";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyRow {
    pub name: String,
    pub note: String,
    pub used_by: Vec<String>,
    pub set_at: i64,
}

/// Keyed by name; a BTreeMap keeps the JSON object sorted.
type Index = BTreeMap<String, KeyRow>;

pub fn set(name: &str, value: &str, note: Option<&str>, used_by: &[String]) -> Result<()> {
    set_in(&vault_dir(), name, value, note, used_by)
}

pub fn rm(name: &str) -> Result<bool> {
    rm_in(&vault_dir(), name)
}

pub fn list() -> Result<Vec<KeyRow>> {
    list_in(&vault_dir())
}

pub(crate) fn get_all(names: &[&str]) -> Result<Vec<String>> {
    get_all_in(&vault_dir(), names)
}

/// `set` with an identity the caller already unlocked: a command storing several
/// keys unlocks once, not once per key.
pub(crate) fn set_with(
    id: &Identity,
    name: &str,
    value: &str,
    note: Option<&str>,
    used_by: &[String],
) -> Result<()> {
    set_with_in(&vault_dir(), id, name, value, note, used_by)
}

pub(crate) fn get_all_with(id: &Identity, names: &[&str]) -> Result<Vec<String>> {
    get_all_with_in(&vault_dir(), id, names)
}

pub fn find_by_value(value: &str) -> Result<Option<String>> {
    find_by_value_in(&vault_dir(), value)
}

pub fn record_use(name: &str, program: &str) {
    record_use_in(&vault_dir(), name, program)
}

pub fn uses(name: &str) -> Vec<(i64, String)> {
    uses_in(&vault_dir(), name)
}

/// `^[a-z0-9][a-z0-9._-]{0,63}$`: no separators, no leading dot, so a name is
/// always one plain file in the vault dir.
pub fn valid_name(name: &str) -> bool {
    let b = name.as_bytes();
    let alnum = |c: &u8| c.is_ascii_lowercase() || c.is_ascii_digit();
    (1..=64).contains(&b.len())
        && alnum(&b[0])
        && b[1..]
            .iter()
            .all(|c| alnum(c) || matches!(c, b'.' | b'_' | b'-'))
}

fn check_name(name: &str) -> Result<()> {
    // The name is left out: a refused name is often a pasted value.
    if !valid_name(name) {
        bail!(
            "invalid key name: use 1 to 64 of a-z, 0-9, '.', '_', '-', starting with a letter or digit"
        );
    }
    Ok(())
}

/// Replaces the value; replaces the note only when one is given; adds `used_by`
/// entries not already listed.
pub fn set_in(
    root: &Path,
    name: &str,
    value: &str,
    note: Option<&str>,
    used_by: &[String],
) -> Result<()> {
    check_name(name)?;
    let (id, _) = load_or_create_in(root)?;
    set_with_in(root, &id, name, value, note, used_by)
}

pub(crate) fn set_with_in(
    root: &Path,
    id: &Identity,
    name: &str,
    value: &str,
    note: Option<&str>,
    used_by: &[String],
) -> Result<()> {
    check_name(name)?;
    let ciphertext = age::encrypt(&recipient(id), value.as_bytes())
        .map_err(|e| anyhow!("encrypting key {name}: {e}"))?;

    let _lock = lock(root)?;
    write_atomic(&key_path(root, name), &ciphertext)?;
    let mut index = read_index(root)?;
    let row = index.entry(name.to_string()).or_insert_with(|| KeyRow {
        name: name.to_string(),
        note: String::new(),
        used_by: Vec::new(),
        set_at: 0,
    });
    if let Some(note) = note {
        row.note = note.to_string();
    }
    for program in used_by {
        if !row.used_by.contains(program) {
            row.used_by.push(program.clone());
        }
    }
    row.set_at = now();
    write_index(root, &index)
}

pub fn rm_in(root: &Path, name: &str) -> Result<bool> {
    check_name(name)?;
    if !root.exists() {
        return Ok(false);
    }
    let _lock = lock(root)?;
    // Row first, file second: a crash in between leaves an unlisted file, which
    // nothing reads, never a row whose file is gone.
    let mut index = read_index(root)?;
    let had_row = index.remove(name).is_some();
    if had_row {
        write_index(root, &index)?;
    }
    let had_file = match std::fs::remove_file(key_path(root, name)) {
        Ok(()) => true,
        Err(e) if e.kind() == ErrorKind::NotFound => false,
        Err(e) => return Err(e).with_context(|| format!("removing key {name}")),
    };
    // A later key of the same name starts with no history.
    let _ = std::fs::remove_file(root.join(USED).join(name));
    Ok(had_file || had_row)
}

pub fn list_in(root: &Path) -> Result<Vec<KeyRow>> {
    Ok(read_index(root)?.into_values().collect())
}

/// Every file is read before the identity is loaded, and the identity is loaded
/// once: a missing key fails without touching the keychain, and N keys cost one
/// keychain access, not N prompts.
pub(crate) fn get_all_in(root: &Path, names: &[&str]) -> Result<Vec<String>> {
    let ciphertexts = read_all(root, names)?;
    // The load error is dropped: it can name keychain internals or paths.
    let (id, _) =
        load_in(root).map_err(|_| anyhow!("the vault cannot be unlocked on this machine"))?;
    decrypt_all(&id, names, ciphertexts)
}

pub(crate) fn get_all_with_in(root: &Path, id: &Identity, names: &[&str]) -> Result<Vec<String>> {
    let ciphertexts = read_all(root, names)?;
    decrypt_all(id, names, ciphertexts)
}

fn read_all(root: &Path, names: &[&str]) -> Result<Vec<Vec<u8>>> {
    for name in names {
        check_name(name)?;
    }
    names.iter().map(|name| read_key(root, name)).collect()
}

fn decrypt_all(id: &Identity, names: &[&str], ciphertexts: Vec<Vec<u8>>) -> Result<Vec<String>> {
    names
        .iter()
        .zip(ciphertexts)
        .map(|(name, ciphertext)| decrypt(id, name, &ciphertext))
        .collect()
}

/// A key that cannot be read or decrypted (corrupt, or encrypted to another
/// identity) is skipped, so one bad file does not hide the rest of the vault.
pub fn find_by_value_in(root: &Path, value: &str) -> Result<Option<String>> {
    let names: Vec<String> = read_index(root)?
        .into_keys()
        .filter(|name| valid_name(name))
        .collect();
    if names.is_empty() {
        return Ok(None);
    }
    let (id, _) = load_in(root)?;
    Ok(names.into_iter().find(|name| {
        read_key(root, name)
            .and_then(|ciphertext| decrypt(&id, name, &ciphertext))
            .is_ok_and(|plain| plain == value)
    }))
}

/// No lock: many MCP servers may start at once, and an O_APPEND write of one
/// short line does not interleave. Never creates the vault dir itself.
pub fn record_use_in(root: &Path, name: &str, program: &str) {
    if !valid_name(name) || !root.is_dir() {
        return;
    }
    let dir = root.join(USED);
    let line = format!("{} {}\n", now(), program.replace(['\n', '\r'], " "));
    let _ = std::fs::create_dir_all(&dir).and_then(|()| {
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join(name))?
            .write_all(line.as_bytes())
    });
}

pub fn uses_in(root: &Path, name: &str) -> Vec<(i64, String)> {
    if !valid_name(name) {
        return Vec::new();
    }
    let text = std::fs::read_to_string(root.join(USED).join(name)).unwrap_or_default();
    text.lines()
        .rev()
        .filter_map(|line| {
            let (ts, program) = line.split_once(' ')?;
            let program = program.trim();
            (!program.is_empty()).then_some((ts.parse().ok()?, program.to_string()))
        })
        .collect()
}

/// age 0.13 deprecates X25519; the vault design picked it (see identity.rs).
#[allow(deprecated)]
fn recipient(id: &Identity) -> age::x25519::Recipient {
    id.to_public()
}

/// The error never carries the plaintext: age errors do not, and the UTF-8 error
/// (which holds the bytes) is dropped.
fn decrypt(id: &Identity, name: &str, ciphertext: &[u8]) -> Result<String> {
    let plain = age::decrypt(id, ciphertext).map_err(|e| anyhow!("decrypting key {name}: {e}"))?;
    String::from_utf8(plain).map_err(|_| anyhow!("key {name} is not UTF-8"))
}

fn key_path(root: &Path, name: &str) -> std::path::PathBuf {
    root.join(format!("{name}.age"))
}

fn read_key(root: &Path, name: &str) -> Result<Vec<u8>> {
    match std::fs::read(key_path(root, name)) {
        Err(e) if e.kind() == ErrorKind::NotFound => bail!("no key named {name} in the vault"),
        read => read.with_context(|| format!("reading key {name}")),
    }
}

fn lock(root: &Path) -> Result<File> {
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(root.join(LOCK))
        .with_context(|| format!("opening the vault index lock in {}", root.display()))?;
    file.lock().context("locking the vault index")?;
    Ok(file)
}

fn read_index(root: &Path) -> Result<Index> {
    let path = root.join(INDEX);
    match std::fs::read(&path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .with_context(|| format!("parsing the vault index {}", path.display())),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(Index::new()),
        Err(e) => Err(e).with_context(|| format!("reading the vault index {}", path.display())),
    }
}

fn write_index(root: &Path, index: &Index) -> Result<()> {
    write_atomic(&root.join(INDEX), &serde_json::to_vec_pretty(index)?)
}

/// A unique mode-600 temp file in the same dir, renamed over `path`, so a reader
/// sees the old file or the new one, never half of either.
fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let dir = path.parent().context("vault path has no parent")?;
    let file = path.file_name().context("vault path has no file name")?;
    let tmp = dir.join(format!(
        ".{}.{}.{}",
        file.to_string_lossy(),
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    let written = opts
        .open(&tmp)
        .and_then(|mut f| {
            f.write_all(bytes)?;
            f.sync_all()
        })
        .and_then(|()| std::fs::rename(&tmp, path));
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    written.with_context(|| format!("writing {}", path.display()))
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};

    use crate::vault::identity::LOADS;

    fn get_in(root: &Path, name: &str) -> Result<String> {
        get_all_in(root, &[name]).map(|mut v| v.remove(0))
    }

    fn vault() -> (tempfile::TempDir, PathBuf) {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join("vault");
        (home, root)
    }

    /// Every file under `root` with its bytes, so a test can tell whether anything moved.
    fn snapshot(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
        walkdir::WalkDir::new(root)
            .into_iter()
            .flatten()
            .filter(|e| e.file_type().is_file())
            .map(|e| (e.path().to_path_buf(), std::fs::read(e.path()).unwrap()))
            .collect()
    }

    #[test]
    fn set_then_get_round_trips() {
        let (_home, root) = vault();
        set_in(&root, "a", "value-one", None, &[]).unwrap();
        assert!(get_in(&root, "a").unwrap() == "value-one", "value mismatch");
    }

    #[test]
    fn index_holds_no_value() {
        let (_home, root) = vault();
        set_in(&root, "gh", "canary-9f3e1a", Some("a note"), &["gh".into()]).unwrap();
        let index = std::fs::read(root.join("index.json")).unwrap();
        let canary = b"canary-9f3e1a";
        assert!(!index.windows(canary.len()).any(|w| w == canary));
        let files = snapshot(&root);
        assert!(files.contains_key(&root.join("gh.age")));
        for (path, bytes) in files {
            assert!(
                !bytes.windows(canary.len()).any(|w| w == canary),
                "plaintext value in {}",
                path.display()
            );
        }
        let rows = list_in(&root).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].name, "gh");
        assert_eq!(rows[0].note, "a note");
        assert_eq!(rows[0].used_by, vec!["gh".to_string()]);
    }

    #[test]
    fn rm_removes_file_and_row() {
        let (_home, root) = vault();
        set_in(&root, "a", "v", None, &[]).unwrap();
        set_in(&root, "b", "w", None, &[]).unwrap();
        assert!(rm_in(&root, "a").unwrap());
        assert!(!root.join("a.age").exists());
        let names: Vec<String> = list_in(&root)
            .unwrap()
            .into_iter()
            .map(|r| r.name)
            .collect();
        assert_eq!(names, vec!["b".to_string()]);
        assert!(!rm_in(&root, "a").unwrap());
    }

    #[test]
    fn refuses_bad_names() {
        let bad = ["../x", "a/b", "", "A", &"a".repeat(65)];
        // A fresh vault: a refused name creates nothing, not even the identity.
        let (_home, root) = vault();
        for name in bad {
            assert!(set_in(&root, name, "v", None, &[]).is_err());
            assert!(!root.exists(), "{name:?} created the vault");
        }
        // An existing vault: nothing in it changes.
        set_in(&root, "ok", "v", None, &[]).unwrap();
        let before = snapshot(&root);
        for name in bad {
            assert!(set_in(&root, name, "v", None, &[]).is_err());
            assert!(snapshot(&root) == before, "{name:?} changed the vault");
        }
        assert!(valid_name(&"a".repeat(64)));
        assert!(valid_name("gh.token_2-x"));
    }

    #[test]
    fn find_by_value_matches_exactly() {
        let (_home, root) = vault();
        assert_eq!(find_by_value_in(&root, "tok-1").unwrap(), None);
        set_in(&root, "a", "tok-1", None, &[]).unwrap();
        set_in(&root, "b", "tok-12", None, &[]).unwrap();
        assert_eq!(find_by_value_in(&root, "tok-1").unwrap(), Some("a".into()));
        assert_eq!(find_by_value_in(&root, "tok-12").unwrap(), Some("b".into()));
        assert_eq!(find_by_value_in(&root, "tok-").unwrap(), None);
        assert_eq!(find_by_value_in(&root, "tok-1 ").unwrap(), None);
    }

    #[test]
    fn set_replaces_value_and_note() {
        let (_home, root) = vault();
        set_in(&root, "a", "old", Some("first"), &["x".into()]).unwrap();
        set_in(&root, "a", "new", None, &["y".into()]).unwrap();
        assert!(get_in(&root, "a").unwrap() == "new", "value mismatch");
        let row = &list_in(&root).unwrap()[0];
        assert_eq!(row.note, "first");
        assert_eq!(row.used_by, vec!["x".to_string(), "y".to_string()]);
        set_in(&root, "a", "new", Some("second"), &[]).unwrap();
        assert_eq!(list_in(&root).unwrap()[0].note, "second");
    }

    #[test]
    fn get_all_loads_the_identity_once() {
        let (_home, root) = vault();
        for (name, value) in [("a", "va"), ("b", "vb"), ("c", "vc")] {
            set_in(&root, name, value, None, &[]).unwrap();
        }
        LOADS.with(|n| n.set(0));
        let values = get_all_in(&root, &["a", "b", "c"]).unwrap();
        assert!(values == ["va", "vb", "vc"], "value mismatch");
        assert_eq!(LOADS.with(|n| n.get()), 1);
        // A missing key fails before any load, naming the key.
        LOADS.with(|n| n.set(0));
        let err = get_all_in(&root, &["a", "nope"]).unwrap_err().to_string();
        assert!(err.contains("nope"), "{err}");
        assert_eq!(LOADS.with(|n| n.get()), 0);
    }

    /// adopt stores and reads back K keys on one unlock (#1094 review).
    #[test]
    fn the_with_variants_never_load_the_identity() {
        let (_home, root) = vault();
        let (id, _) = load_or_create_in(&root).unwrap();
        LOADS.with(|n| n.set(0));
        for (name, value) in [("a", "va"), ("b", "vb"), ("c", "vc")] {
            set_with_in(&root, &id, name, value, None, &["s".into()]).unwrap();
        }
        assert_eq!(LOADS.with(|n| n.get()), 0, "set_with loaded the identity");
        let values = get_all_with_in(&root, &id, &["a", "b", "c"]).unwrap();
        assert!(values == ["va", "vb", "vc"], "value mismatch");
        assert_eq!(LOADS.with(|n| n.get()), 0);
        assert_eq!(list_in(&root).unwrap()[0].used_by, vec!["s".to_string()]);
    }

    #[test]
    fn missing_key_error_names_the_key() {
        let (_home, root) = vault();
        set_in(&root, "a", "v", None, &[]).unwrap();
        let err = get_in(&root, "nope").unwrap_err().to_string();
        assert!(err.contains("nope"), "{err}");
    }

    #[test]
    fn uses_are_newest_first_and_skip_malformed_lines() {
        let (_home, root) = vault();
        record_use_in(&root, "gh", "sh");
        assert!(!root.exists(), "record_use created the vault");
        std::fs::create_dir_all(root.join("used")).unwrap();
        std::fs::write(
            root.join("used/gh"),
            "100 sh\ngarbage\n200 node\nx y\n300 \n",
        )
        .unwrap();
        record_use_in(&root, "gh", "npx");
        let uses = uses_in(&root, "gh");
        assert_eq!(uses.len(), 3);
        assert_eq!(uses[0].1, "npx");
        assert_eq!(&uses[1..], &[(200, "node".into()), (100, "sh".into())]);
        assert!(uses_in(&root, "none").is_empty());
    }

    #[test]
    fn rm_drops_row_before_file() {
        let (_home, root) = vault();
        set_in(&root, "a", "v", None, &[]).unwrap();
        // An index that cannot be read stands in for a crash before the index write.
        std::fs::remove_file(root.join("index.json")).unwrap();
        std::fs::create_dir(root.join("index.json")).unwrap();
        assert!(rm_in(&root, "a").is_err());
        assert!(root.join("a.age").exists(), "file deleted before the row");
    }

    #[test]
    fn find_by_value_skips_foreign_key() {
        let (_home, root) = vault();
        set_in(&root, "0bad", "x", None, &[]).unwrap();
        set_in(&root, "0gone", "x", None, &[]).unwrap();
        set_in(&root, "a", "tok-a", None, &[]).unwrap();
        std::fs::write(root.join("0bad.age"), b"junk, not age").unwrap();
        std::fs::remove_file(root.join("0gone.age")).unwrap();
        assert_eq!(find_by_value_in(&root, "tok-a").unwrap(), Some("a".into()));
        assert_eq!(find_by_value_in(&root, "absent").unwrap(), None);
    }

    #[test]
    fn find_by_value_ignores_bad_index_names() {
        let (home, root) = vault();
        set_in(&root, "evil", "tok-x", None, &[]).unwrap();
        // A hand-edited index row pointing outside the vault dir.
        std::fs::rename(root.join("evil.age"), home.path().join("evil.age")).unwrap();
        let index = std::fs::read_to_string(root.join("index.json")).unwrap();
        std::fs::write(
            root.join("index.json"),
            index.replace("\"evil\"", "\"../evil\""),
        )
        .unwrap();
        assert_eq!(find_by_value_in(&root, "tok-x").unwrap(), None);
    }
}
