use colored::*;
use std::path::{Path, PathBuf};

pub fn print_help() {
    println!(
        "\n{} {}: Open the desktop app",
        "contexere".bold().cyan(),
        "app".bold().yellow()
    );
    println!("\n{}", "USAGE:".bold().bright_white());
    println!("  contexere {}", "app".cyan());

    println!("\n{}", "DESCRIPTION:".bold().bright_white());
    println!("  On Apple silicon Macs, `brew install fajarhide/tap/contexere` puts the app");
    println!("  beside the CLI, and `brew upgrade` moves both. This opens that copy, or");
    println!("  one in /Applications.");
    println!();
}

const FLAGS: super::Flags = &[];

/// Where the app can be, most specific first: the brew keg this binary lives in
/// (`<keg>/bin/contexere` beside `<keg>/Contexere.app`, #1284), then the usual folders.
fn candidates(exe: &Path, home: Option<&Path>) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(keg) = exe.parent().and_then(Path::parent) {
        out.push(keg.join("Contexere.app"));
    }
    out.push(PathBuf::from("/Applications/Contexere.app"));
    if let Some(h) = home {
        out.push(h.join("Applications/Contexere.app"));
    }
    out
}

pub fn run(args: &[String]) -> Result<(), String> {
    if super::wants_help(args) {
        print_help();
        return Ok(());
    }
    super::check_flags("app", args, FLAGS).map_err(|e| e.to_string())?;

    if !cfg!(target_os = "macos") {
        return Err("the desktop app for Linux is the .deb or .AppImage on \
             https://github.com/fajarhide/contexere/releases"
            .into());
    }
    // `bin/contexere` is a symlink into the keg, so resolve it before looking beside it.
    let exe = std::env::current_exe()
        .and_then(|p| p.canonicalize())
        .map_err(|e| format!("cannot find this binary: {e}"))?;
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let app = candidates(&exe, home.as_deref())
        .into_iter()
        .find(|p| p.is_dir())
        .ok_or(
            "the desktop app is not installed. On an Apple silicon Mac run \
             `brew upgrade fajarhide/tap/contexere`",
        )?;
    let status = std::process::Command::new("open")
        .arg(&app)
        .status()
        .map_err(|e| format!("open: {e}"))?;
    if !status.success() {
        return Err(format!("open {} failed", app.display()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn looks_in_the_keg_before_the_applications_folders() {
        let c = candidates(
            Path::new("/opt/homebrew/Cellar/contexere/0.9.5/bin/contexere"),
            Some(Path::new("/Users/u")),
        );
        assert_eq!(
            c,
            [
                PathBuf::from("/opt/homebrew/Cellar/contexere/0.9.5/Contexere.app"),
                PathBuf::from("/Applications/Contexere.app"),
                PathBuf::from("/Users/u/Applications/Contexere.app"),
            ]
        );
    }
}
