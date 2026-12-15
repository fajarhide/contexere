//! #1097: the leak check behind the manual `canary-e2e` workflow. A real agent ran with a
//! canary key behind host masking; this searches every tree it could have written to.
//!
//! Ignored by default, since it needs a canary and the trees from the run:
//! `CONTEXERE_E2E_CANARY=... CONTEXERE_E2E_ROOTS=dir1:dir2 cargo test --test canary_e2e -- --ignored`
//! It prints path, line and encoding of each hit, never the line itself.

use std::path::PathBuf;

use contexere::guard::canary;

#[test]
#[ignore = "needs CONTEXERE_E2E_CANARY and CONTEXERE_E2E_ROOTS from a real host run"]
fn finds_no_canary_in_any_searched_tree() {
    let canary = std::env::var("CONTEXERE_E2E_CANARY").expect("CONTEXERE_E2E_CANARY is set");
    // An empty or short needle matches everywhere and would hide a real result.
    assert!(
        canary.starts_with("CONTEXERE_CANARY_") && canary.len() >= 33,
        "CONTEXERE_E2E_CANARY is not a CONTEXERE_CANARY_ value"
    );
    let roots: Vec<PathBuf> = std::env::split_paths(
        &std::env::var_os("CONTEXERE_E2E_ROOTS").expect("CONTEXERE_E2E_ROOTS is set"),
    )
    .filter(|p| !p.as_os_str().is_empty())
    .collect();
    assert!(!roots.is_empty(), "CONTEXERE_E2E_ROOTS names no directory");

    let mut leaks = 0;
    for root in &roots {
        let hits = canary::find(root, &canary)
            .unwrap_or_else(|e| panic!("could not search {}: {e}", root.display()));
        println!("{}: {} hit(s)", root.display(), hits.len());
        for h in &hits {
            println!("  leak: {}:{} ({})", h.path.display(), h.line, h.encoding);
        }
        leaks += hits.len();
    }
    assert_eq!(leaks, 0, "the canary leaked, see the leak lines above");
}
