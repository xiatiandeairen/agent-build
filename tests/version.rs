//! `agb --version` names the commit the binary was built from.
mod support;

use support::*;

// A36
#[test]
fn version_names_the_commit_it_was_built_from() {
    let w = World::new("version");
    for flag in ["--version", "-V"] {
        let r = w.run(&w.root, &[flag], &[]);
        assert_eq!(r.code(), 0, "{}", r.all());
        let out = r.stdout();
        let commit = out.trim().strip_prefix(&format!("agb {} (", env!("CARGO_PKG_VERSION"))).and_then(|s| s.strip_suffix(')'));
        let commit = commit.unwrap_or_else(|| panic!("unexpected: {out}"));
        let hex = commit.trim_end_matches("-dirty");
        assert!(hex == "unknown" || (hex.len() == 7 && hex.chars().all(|c| c.is_ascii_hexdigit())), "{out}");
        assert!(!w.cache().join("slots").exists());
    }
}
