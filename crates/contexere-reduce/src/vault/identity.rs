//! One age X25519 identity per machine, kept in the OS keychain, or in a mode-600
//! file where the machine has no keychain backend. The secret string never reaches
//! an error, a log or stdout.

use std::io::Write;
use std::path::{Path, PathBuf};

use age::secrecy::ExposeSecret;
use age::x25519::Identity;
use anyhow::{Context, Result, anyhow, bail};

const SERVICE: &str = "contexere-vault";
const ACCOUNT: &str = "identity";
const FILE: &str = "identity";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backend {
    Keychain,
    File,
}

impl Backend {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Keychain => "keychain",
            Self::File => "file (mode 600, weaker)",
        }
    }
}

pub fn vault_dir() -> PathBuf {
    crate::paths::config_home().join("vault")
}

pub fn backend() -> Backend {
    backend_in(&vault_dir())
}

pub fn load() -> Result<(Identity, Backend)> {
    load_in(&vault_dir())
}

pub fn load_or_create() -> Result<(Identity, Backend)> {
    load_or_create_in(&vault_dir())
}

/// Which backend `root` uses. Probes the keychain with an account that never
/// exists, so the lookup cannot unlock anything or prompt.
pub fn backend_in(root: &Path) -> Backend {
    if !keychain_wanted(root) {
        return Backend::File;
    }
    match keyring::Entry::new(SERVICE, "probe").and_then(|e| e.get_password()) {
        Err(e) if no_backend(&e) => Backend::File,
        _ => Backend::Keychain,
    }
}

/// Never creates anything: no identity yet is an error.
pub fn load_in(root: &Path) -> Result<(Identity, Backend)> {
    if backend_in(root) == Backend::Keychain {
        return match keychain_get()? {
            Some(id) => Ok((id, Backend::Keychain)),
            None => bail!("no vault identity in the keychain yet"),
        };
    }
    let path = root.join(FILE);
    if !path.exists() {
        bail!("no vault identity at {}", path.display());
    }
    Ok((read_file(&path)?, Backend::File))
}

pub fn load_or_create_in(root: &Path) -> Result<(Identity, Backend)> {
    if backend_in(root) == Backend::Keychain {
        if let Some(id) = keychain_get()? {
            return Ok((id, Backend::Keychain));
        }
        let id = generate();
        entry()?
            .set_password(id.to_string().expose_secret())
            .map_err(keyring_error)?;
        return Ok((id, Backend::Keychain));
    }
    let path = root.join(FILE);
    if path.exists() {
        return Ok((read_file(&path)?, Backend::File));
    }
    Ok((create_file(root, &path)?, Backend::File))
}

/// The keychain item is global, so only the real vault dir may use it: a custom
/// root (tests, later tasks) always gets the file. A file identity, once made,
/// stays this machine's identity even if a keychain appears later.
fn keychain_wanted(root: &Path) -> bool {
    std::env::var("CONTEXERE_VAULT_BACKEND").as_deref() != Ok("file")
        && root == vault_dir()
        && !root.join(FILE).exists()
}

/// "There is no keychain here", as opposed to a locked one or a denial, which
/// stay errors. keyring reports them differently per platform.
fn no_backend(e: &keyring::Error) -> bool {
    match e {
        // macOS: no such or unavailable keychain; Windows: no logon session.
        // A denial or a locked keychain arrives there as PlatformFailure.
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        keyring::Error::NoStorageAccess(_) => true,
        // Linux: no D-Bus or no Secret Service. Locked and Prompt arrive as
        // NoStorageAccess.
        #[cfg(target_os = "linux")]
        keyring::Error::PlatformFailure(_) => true,
        _ => false,
    }
}

/// age 0.13 deprecates X25519 in favour of its post-quantum hybrid; the vault
/// design picked X25519 (2026-12-16), so the deprecation is accepted here only.
#[allow(deprecated)]
fn generate() -> Identity {
    Identity::generate()
}

fn entry() -> Result<keyring::Entry> {
    keyring::Entry::new(SERVICE, ACCOUNT).map_err(keyring_error)
}

fn keychain_get() -> Result<Option<Identity>> {
    match entry()?.get_password() {
        Ok(s) => s
            .trim()
            .parse()
            .map(Some)
            .map_err(|e| anyhow!("the keychain's vault identity is not an age identity: {e}")),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(e) => Err(keyring_error(e)),
    }
}

/// BadEncoding carries the stored bytes, so it is replaced rather than wrapped.
fn keyring_error(e: keyring::Error) -> anyhow::Error {
    match e {
        keyring::Error::BadEncoding(_) => anyhow!("keychain: the vault identity is not UTF-8"),
        e => anyhow!("keychain: {e}"),
    }
}

fn read_file(path: &Path) -> Result<Identity> {
    let s = std::fs::read_to_string(path)
        .with_context(|| format!("reading vault identity {}", path.display()))?;
    s.trim()
        .parse()
        .map_err(|e| anyhow!("{} is not an age identity: {e}", path.display()))
}

/// Written to a temp file at mode 600, then hard-linked into place, which fails if
/// another process got there first; that one's identity is then the one used.
fn create_file(root: &Path, path: &Path) -> Result<Identity> {
    std::fs::create_dir_all(root).with_context(|| format!("creating {}", root.display()))?;
    crate::paths::restrict_to_owner(root)?;
    let id = generate();
    let tmp = root.join(format!(".{FILE}.{}", std::process::id()));
    let _ = std::fs::remove_file(&tmp); // left by a crashed run with the same pid
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    let written = opts.open(&tmp).and_then(|mut f| {
        f.write_all(id.to_string().expose_secret().as_bytes())?;
        f.sync_all()
    });
    let linked = written
        .and_then(|()| crate::paths::restrict_to_owner(&tmp))
        .and_then(|()| std::fs::hard_link(&tmp, path));
    let _ = std::fs::remove_file(&tmp);
    match linked {
        Ok(()) => Ok(id),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => read_file(path),
        Err(e) => Err(e).with_context(|| format!("writing vault identity {}", path.display())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn creates_file_identity_with_mode_600() {
        use std::os::unix::fs::PermissionsExt;
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join("vault");
        load_or_create_in(&root).unwrap();
        let mode = std::fs::metadata(root.join("identity"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn load_does_not_create() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join("vault");
        assert!(load_in(&root).is_err());
        assert!(!root.exists());
    }

    #[test]
    fn same_identity_twice() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join("vault");
        let (first, _) = load_or_create_in(&root).unwrap();
        let (second, _) = load_or_create_in(&root).unwrap();
        assert_eq!(
            first.to_public().to_string(),
            second.to_public().to_string()
        );
    }

    #[test]
    fn rejects_a_malformed_identity_file() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join("vault");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("identity"), "not an age identity").unwrap();
        assert!(load_in(&root).is_err());
    }
}
