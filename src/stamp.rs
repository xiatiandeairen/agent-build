//! Which commit this agb was built from (`agb --version`), and one stderr line when the checkout it
//! was installed from has since moved on in the program or the skill: `just install` puts both in
//! place together, so a newer checkout means the installed pair is behind what the author wrote.
use std::process::Command;

const COMMIT: &str = env!("AGB_COMMIT");
const DIRTY: &str = env!("AGB_DIRTY");
const SOURCE_DIR: &str = env!("AGB_SOURCE_DIR");
/// What `just install` installs; a commit touching only these paths changes what agents get.
const INSTALLED: [&str; 5] = ["src", "crates", "Cargo.toml", "Cargo.lock", "skill"];

fn short(commit: &str) -> &str {
    commit.get(..7).unwrap_or(commit)
}

pub fn version() -> String {
    let commit = if COMMIT.is_empty() { "unknown" } else { short(COMMIT) };
    let dirty = if DIRTY.is_empty() { "" } else { "-dirty" };
    format!("agb {} ({commit}{dirty})", env!("CARGO_PKG_VERSION"))
}

pub fn warn_if_behind() {
    if COMMIT.is_empty() {
        return;
    }
    let git = |args: &[&str]| Command::new("git").arg("-C").arg(SOURCE_DIR).args(args).output().ok();
    let Some(head) = git(&["rev-parse", "HEAD"]).filter(|o| o.status.success()) else {
        return;
    };
    let head = String::from_utf8_lossy(&head.stdout).trim().to_string();
    if head == COMMIT {
        return;
    }
    let mut diff = vec!["diff", "--quiet", COMMIT, &head, "--"];
    diff.extend(INSTALLED);
    if git(&diff).is_some_and(|o| o.status.code() == Some(1)) {
        eprintln!(
            "agb: this agb is {} but {SOURCE_DIR} is at {}; run `just install` there to get the newer agb and its skill",
            short(COMMIT),
            short(&head)
        );
    }
}
