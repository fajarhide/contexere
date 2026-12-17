//! One age X25519 identity per machine, kept in the OS keychain, or in a mode-600
//! file where the machine has no keychain backend. The secret string never reaches
//! an error, a log or stdout.
//!
//! An existing `identity` file wins over the keychain, for reads as well as
//! creation: a machine that once fell back to the file keeps using it, even after
//! a keychain becomes reachable.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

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

#[cfg(test)]
thread_local! {
    /// Identity loads on this test's thread, so a test can hold a caller to one unlock.
    pub(crate) static LOADS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Never creates anything: no identity yet is an error.
pub fn load_in(root: &Path) -> Result<(Identity, Backend)> {
    #[cfg(test)]
    LOADS.with(|n| n.set(n.get() + 1));
    let backend = backend_in(root);
    match find(root, backend)? {
        Some(id) => Ok((id, backend)),
        None if backend == Backend::Keychain => bail!("no vault identity in the keychain yet"),
        None => bail!("no vault identity at {}", root.join(FILE).display()),
    }
}

pub fn load_or_create_in(root: &Path) -> Result<(Identity, Backend)> {
    #[cfg(test)]
    LOADS.with(|n| n.set(n.get() + 1));
    std::fs::create_dir_all(root).with_context(|| format!("creating {}", root.display()))?;
    crate::paths::restrict_to_owner(root)?;
    // Two processes must not both see "none yet" and each make an identity: the
    // second keychain write would replace the first, orphaning its keys.
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(root.join(".lock"))
        .with_context(|| format!("opening the vault lock in {}", root.display()))?;
    lock.lock().context("locking the vault")?;

    let backend = backend_in(root);
    if let Some(id) = find(root, backend)? {
        return Ok((id, backend));
    }
    if holds_keys(root) {
        bail!(
            "the vault identity is missing but {} holds keys; refusing to create a second identity",
            root.display()
        );
    }
    let id = match backend {
        Backend::Keychain => {
            entry()?
                .set_password(generate().to_string().expose_secret())
                .map_err(keyring_error)?;
            keychain_get()?.context("the keychain did not keep the new vault identity")?
        }
        Backend::File => create_file(root)?,
    };
    Ok((id, backend))
}

fn find(root: &Path, backend: Backend) -> Result<Option<Identity>> {
    let path = root.join(FILE);
    match backend {
        Backend::Keychain => keychain_get(),
        Backend::File if path.exists() => read_file(&path).map(Some),
        Backend::File => Ok(None),
    }
}

/// Any `*.age` file means keys were encrypted to an identity that no longer loads.
fn holds_keys(root: &Path) -> bool {
    std::fs::read_dir(root).is_ok_and(|entries| {
        entries
            .flatten()
            .any(|e| e.path().extension().is_some_and(|x| x == "age"))
    })
}

fn keychain_wanted(root: &Path) -> bool {
    keychain_wanted_with(
        std::env::var("CONTEXERE_VAULT_BACKEND").ok().as_deref(),
        root,
    )
}

/// The keychain item is global, so only the real vault dir may use it: a custom
/// root (tests, later tasks) always gets the file.
fn keychain_wanted_with(forced: Option<&str>, root: &Path) -> bool {
    forced != Some("file") && root == vault_dir() && !root.join(FILE).exists()
}

/// "There is no keychain here", as opposed to a locked one or a denial, which
/// stay errors. keyring reports them differently per platform.
fn no_backend(e: &keyring::Error) -> bool {
    match e {
        // macOS: no such or unavailable keychain; Windows: no logon session.
        // A denial or a locked keychain arrives there as PlatformFailure.
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        keyring::Error::NoStorageAccess(_) => true,
        // Linux: keyring 3.6.3 puts every secret-service error except Locked,
        // NoResult and Prompt under PlatformFailure, a D-Bus AccessDenied included.
        #[cfg(target_os = "linux")]
        keyring::Error::PlatformFailure(inner) => inner
            .downcast_ref::<secret_service::Error>()
            .is_some_and(service_unreachable),
        _ => false,
    }
}

/// Only a connection-level failure: secret-service already folds "no session
/// bus" and "no such interface" into Unavailable; a bus with no Secret Service
/// owner answers ServiceUnknown or NameHasNoOwner.
#[cfg(target_os = "linux")]
fn service_unreachable(e: &secret_service::Error) -> bool {
    use zbus::fdo::Error as Fdo;
    let gone = |f: &Fdo| matches!(f, Fdo::ServiceUnknown(_) | Fdo::NameHasNoOwner(_));
    match e {
        secret_service::Error::Unavailable => true,
        secret_service::Error::ZbusFdo(f) => gone(f),
        secret_service::Error::Zbus(zbus::Error::FDO(f)) => gone(f),
        secret_service::Error::Zbus(zbus::Error::MethodError(name, _, _)) => matches!(
            name.as_str(),
            "org.freedesktop.DBus.Error.ServiceUnknown"
                | "org.freedesktop.DBus.Error.NameHasNoOwner"
        ),
        _ => false,
    }
}

/// age 0.13 deprecates X25519 in favour of its post-quantum hybrid; the vault
/// design picked X25519 (2026-12-16), so the deprecation is accepted here only.
#[allow(deprecated)]
pub(crate) fn generate() -> Identity {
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

/// BadEncoding carries the stored bytes, so it is replaced rather than wrapped. A
/// keychain that is there but refuses (locked, as over ssh) gets the way around it.
fn keyring_error(e: keyring::Error) -> anyhow::Error {
    match e {
        keyring::Error::BadEncoding(_) => anyhow!("keychain: the vault identity is not UTF-8"),
        e if no_backend(&e) => anyhow!("keychain: {e}"),
        e => anyhow!(
            "keychain: {e}. If the keychain cannot be unlocked here (over ssh, for example) \
             and the vault holds no keys yet, set CONTEXERE_VAULT_BACKEND=file to keep the \
             vault identity in a mode 600 file. Keys already in the vault need this keychain unlocked"
        ),
    }
}

fn read_file(path: &Path) -> Result<Identity> {
    let s = std::fs::read_to_string(path)
        .with_context(|| format!("reading vault identity {}", path.display()))?;
    s.trim()
        .parse()
        .map_err(|e| anyhow!("{} is not an age identity: {e}", path.display()))
}

/// Written to a unique temp file at mode 600, then hard-linked into place, which
/// fails if someone got there first. Either way the identity returned is the one
/// now at the path.
fn create_file(root: &Path) -> Result<Identity> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let path = root.join(FILE);
    let tmp = root.join(format!(
        ".{FILE}.{}.{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    let written = opts
        .open(&tmp)
        .and_then(|mut f| {
            f.write_all(generate().to_string().expose_secret().as_bytes())?;
            f.sync_all()
        })
        .and_then(|()| crate::paths::restrict_to_owner(&tmp))
        .and_then(|()| match std::fs::hard_link(&tmp, &path) {
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
            linked => linked,
        });
    let _ = std::fs::remove_file(&tmp);
    written.with_context(|| format!("writing vault identity {}", path.display()))?;
    read_file(&path)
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

    #[test]
    fn concurrent_creators_share_one_identity() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join("vault");
        let gate = std::sync::Barrier::new(8);
        let keys: Vec<String> = std::thread::scope(|s| {
            let handles: Vec<_> = (0..8)
                .map(|_| {
                    s.spawn(|| {
                        gate.wait();
                        load_or_create_in(&root).unwrap().0.to_public().to_string()
                    })
                })
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });
        let stored = load_in(&root).unwrap().0.to_public().to_string();
        assert!(
            keys.iter().all(|k| *k == stored),
            "a creator returned another identity"
        );
    }

    #[test]
    fn refuses_a_second_identity_when_keys_exist() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join("vault");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("github.age"), b"ciphertext").unwrap();
        assert!(load_or_create_in(&root).is_err());
        assert!(!root.join("identity").exists());
    }

    #[test]
    fn a_refusing_keychain_names_the_file_backend() {
        let e = keyring::Error::PlatformFailure(Box::new(std::io::Error::other("locked")));
        let msg = keyring_error(e).to_string();
        assert!(msg.contains("CONTEXERE_VAULT_BACKEND=file"), "{msg}");
        assert!(msg.contains("mode 600 file"), "{msg}");
        assert!(msg.contains("holds no keys yet"), "{msg}");
    }

    #[test]
    fn forced_file_backend_skips_the_keychain() {
        assert!(!keychain_wanted_with(Some("file"), &vault_dir()));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn unreachable_service_means_no_backend() {
        let e = keyring::Error::PlatformFailure(Box::new(secret_service::Error::Unavailable));
        assert!(no_backend(&e));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn dbus_access_denied_is_an_error_not_a_fallback() {
        let denied = zbus::fdo::Error::AccessDenied("denied".into());
        let e = keyring::Error::PlatformFailure(Box::new(secret_service::Error::ZbusFdo(denied)));
        assert!(!no_backend(&e));
    }
}
