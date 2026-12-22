// No console window behind the app on Windows release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::{Path, PathBuf};
use std::process::Command;

/// The only calls the window may make: read-only reports (`doctor`, `stats` for a named period, today's
/// timeline, the Workspace list, one Workspace note by name, sync status, the vault's
/// key names), and `retrieve` with a handle. The page never names a program or an
/// argument of its own.
fn allowed(args: &[String]) -> bool {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    match a.as_slice() {
        ["doctor", "--json"]
        | ["stats", "--json"]
        | ["query", "timeline", "today", "--json"]
        | ["workspace", "list", "--json"]
        | ["sync", "status", "--json"]
        | ["vault", "list", "--json"] => true,
        ["stats", "--json", "--since", window] => matches!(*window, "today" | "week" | "all"),
        ["workspace", "show", name, "--json"] => note_name_ok(name),
        ["retrieve", handle] => handle.len() == 16 && handle.bytes().all(|b| b.is_ascii_hexdigit()),
        _ => false,
    }
}

/// A Workspace note name as the CLI writes it: 1 to 64 ASCII letters, digits, `-`,
/// `_` or `.`, starting with a letter or digit and never `..`, so it can never
/// name a path outside its folder.
fn note_name_ok(name: &str) -> bool {
    let b = name.as_bytes();
    !b.is_empty()
        && b.len() <= 64
        && b[0].is_ascii_alphanumeric()
        && b.iter().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.'))
        && !name.contains("..")
}

/// The note file the CLI named, as a real path inside the Workspace root, or None.
/// It must exist, end in `.md`, and resolve (links followed) under the root, so a
/// path from the CLI can never point the OS opener anywhere else.
fn note_path(root: &Path, file: &str) -> Option<PathBuf> {
    let root = root.canonicalize().ok()?;
    let path = root.join(file).canonicalize().ok()?;
    (path.starts_with(&root) && path.is_file() && path.extension().is_some_and(|e| e == "md")).then_some(path)
}

/// A desktop app on macOS does not inherit the shell's PATH, so the places the
/// installers use are tried after it.
fn find_contexere() -> Option<PathBuf> {
    let name = if cfg!(windows) { "contexere.exe" } else { "contexere" };
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
        let home = PathBuf::from(home);
        dirs.push(home.join(".local").join("bin"));
        dirs.push(home.join(".cargo").join("bin"));
    }
    dirs.extend(
        ["/opt/homebrew/bin", "/usr/local/bin", "/home/linuxbrew/.linuxbrew/bin"].map(PathBuf::from),
    );
    dirs.into_iter().map(|d| d.join(name)).find(|p| p.is_file())
}

#[tauri::command]
async fn contexere(args: Vec<String>) -> Result<String, String> {
    run(args).await
}

/// Opens a Workspace note in the OS's editor for `.md` files and returns its path in
/// the Workspace. The page names a note, never a path: the path comes from the CLI
/// and must resolve inside the Workspace root.
#[tauri::command]
async fn open_note(name: String) -> Result<String, String> {
    if !note_name_ok(&name) {
        return Err(format!("not a note name: {name:?}"));
    }
    let list: serde_json::Value = serde_json::from_str(&run(vec!["workspace".into(), "list".into(), "--json".into()]).await?)
        .map_err(|e| e.to_string())?;
    let show: serde_json::Value = serde_json::from_str(&run(vec!["workspace".into(), "show".into(), name, "--json".into()]).await?)
        .map_err(|e| e.to_string())?;
    let root = list["root"].as_str().ok_or("the Workspace has no root")?;
    let file = show["file"].as_str().ok_or("the note has no file")?.to_string();
    let path = note_path(Path::new(root), &file).ok_or("the note's file is not inside the Workspace")?;
    let opener = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(windows) {
        "explorer.exe"
    } else {
        "xdg-open"
    };
    if cfg!(windows) {
        // explorer.exe exits 1 even when it opened the file, so its status says nothing.
        Command::new(opener).arg(&path).spawn().map_err(|e| e.to_string())?;
    } else {
        tauri::async_runtime::spawn_blocking(move || open_with(opener, &path))
            .await
            .map_err(|e| e.to_string())??;
    }
    Ok(file)
}

/// Hands one path to an opener and waits for it, so an opener that fails (no app
/// for `.md`, say) is an error instead of a "done". One argument, no shell: the path
/// cannot become a command.
fn open_with(opener: &str, path: &Path) -> Result<(), String> {
    let status = Command::new(opener).arg(path).status().map_err(|e| format!("{opener}: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{opener} could not open it ({status})"))
    }
}

/// Runs one allowed `contexere` call and returns its stdout.
async fn run(args: Vec<String>) -> Result<String, String> {
    if !allowed(&args) {
        return Err(format!("not a call this app makes: {args:?}"));
    }
    let bin = find_contexere()
        .ok_or_else(|| "missing:no contexere on PATH or in the usual install places".to_string())?;
    let out = tauri::async_runtime::spawn_blocking(move || {
        let mut cmd = Command::new(bin);
        cmd.args(&args).env("CONTEXERE_QUIET", "1");
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut cmd, 0x0800_0000);
        cmd.output()
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())?;
    // `doctor` exits non-zero when something is unhealthy and still prints its report.
    if out.stdout.is_empty() && !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn main() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![contexere, open_note])
        .run(tauri::generate_context!())
        .expect("the Contexere window could not start");
}

#[cfg(test)]
mod tests {
    use super::{allowed, note_path};

    #[cfg(unix)]
    #[test]
    fn an_opener_that_fails_is_an_error() {
        let path = std::env::temp_dir();
        assert!(super::open_with("true", &path).is_ok());
        assert!(super::open_with("false", &path).is_err());
        assert!(super::open_with("no-such-opener-anywhere", &path).is_err());
    }

    #[test]
    fn a_note_path_stays_inside_the_workspace() {
        let root = std::env::temp_dir().join("ctx-ws-test");
        std::fs::create_dir_all(root.join("skills")).expect("create the test Workspace");
        std::fs::write(root.join("skills/deploy-api.md"), "x").expect("write the note");
        std::fs::write(root.join("skills/deploy-api.txt"), "x").expect("write the non-note file");
        std::fs::write(std::env::temp_dir().join("outside.md"), "x").expect("write the file outside the Workspace");
        assert!(note_path(&root, "skills/deploy-api.md").is_some());
        assert!(note_path(&root, "../outside.md").is_none());
        assert!(note_path(&root, "skills/deploy-api.txt").is_none());
        assert!(note_path(&root, "/etc/passwd").is_none());
        assert!(note_path(&root, "skills/missing.md").is_none());
    }

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn allows_the_reports_and_a_retrieve_by_handle() {
        assert!(allowed(&args(&["doctor", "--json"])));
        assert!(allowed(&args(&["query", "timeline", "today", "--json"])));
        assert!(allowed(&args(&["retrieve", "4bcb6a0f7dda2d84"])));
    }

    /// The Savings tables follow the period switch, so stats takes one of its three windows (#1323).
    #[test]
    fn allows_stats_for_the_three_periods_only() {
        for w in ["today", "week", "all"] {
            assert!(allowed(&args(&["stats", "--json", "--since", w])), "{w}");
        }
        assert!(!allowed(&args(&["stats", "--json", "--since", "month"])));
        assert!(!allowed(&args(&["stats", "--json", "--since"])));
    }

    #[test]
    fn refuses_anything_that_writes_or_takes_free_text() {
        assert!(!allowed(&args(&["doctor", "--json", "--fix"])));
        assert!(!allowed(&args(&["reset", "--all"])));
        assert!(!allowed(&args(&["retrieve", "--all"])));
        assert!(!allowed(&args(&["retrieve", "4bcb6a0f7dda2d8"])));
        assert!(!allowed(&args(&["retrieve", "../../etc/passwd"])));
        assert!(!allowed(&args(&[])));
    }

    #[test]
    fn allows_the_workspace_and_vault_reads() {
        assert!(allowed(&args(&["workspace", "list", "--json"])));
        assert!(allowed(&args(&["workspace", "show", "deploy-api", "--json"])));
        assert!(allowed(&args(&["workspace", "show", "handoff-2026-12-07", "--json"])));
        assert!(allowed(&args(&["sync", "status", "--json"])));
        assert!(allowed(&args(&["vault", "list", "--json"])));
    }

    #[test]
    fn refuses_writes_and_odd_note_names() {
        let long = "x".repeat(65);
        for bad in ["../etc/passwd", "skills/deploy-api", "a..b", ".hidden", "has space", "", long.as_str()] {
            assert!(!allowed(&args(&["workspace", "show", bad, "--json"])), "{bad}");
        }
        assert!(!allowed(&args(&["workspace", "show", "deploy-api"])));
        assert!(!allowed(&args(&["vault", "set", "registry-token"])));
        assert!(!allowed(&args(&["vault", "rm", "registry-token"])));
        assert!(!allowed(&args(&["sync"])));
        assert!(!allowed(&args(&["sync", "resolve", "build-vm", "--keep", "laptop"])));
    }
}
