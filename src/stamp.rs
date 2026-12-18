//! Which commit this agb was built from (`agb --version`), and one stderr line when the checkout it
//! was installed from has since moved on in the program: agents read the skill straight from that
//! checkout, so the skill may already describe a newer agb than the installed one.
use std::process::Command;

const COMMIT: &str = env!("AGB_COMMIT");
const DIRTY: &str = env!("AGB_DIRTY");
const SOURCE_DIR: &str = env!("AGB_SOURCE_DIR");
/// The program's sources; the skill is read from the checkout and needs no `just install`.
const INSTALLED: [&str; 4] = ["src", "crates", "Cargo.toml", "Cargo.lock"];

fn short(commit: &str) -> &str {
    commit.get(..7).unwrap_or(commit)
}

pub fn version() -> String {
    let commit = if COMMIT.is_empty() { "unknown" } else { short(COMMIT) };
    let dirty = if DIRTY.is_empty() { "" } else { "-dirty" };
    format!("agb {} ({commit}{dirty})", env!("CARGO_PKG_VERSION"))
}

pub fn warn_if_behind() {
    if let Some(head) = newer_commit(SOURCE_DIR, COMMIT) {
        eprintln!(
            "agb: this agb is {} but {SOURCE_DIR} is at {}; run `just install` there to get the newer agb",
            short(COMMIT),
            short(&head)
        );
    }
}

/// The commit `source_dir` is at, when the program there differs from the one at `commit`.
fn newer_commit(source_dir: &str, commit: &str) -> Option<String> {
    if commit.is_empty() {
        return None;
    }
    let git = |args: &[&str]| Command::new("git").arg("-C").arg(source_dir).args(args).output().ok();
    let head = git(&["rev-parse", "HEAD"]).filter(|o| o.status.success())?;
    let head = String::from_utf8_lossy(&head.stdout).trim().to_string();
    if head == commit {
        return None;
    }
    let mut diff = vec!["diff", "--quiet", commit, &head, "--"];
    diff.extend(INSTALLED);
    git(&diff).is_some_and(|o| o.status.code() == Some(1)).then_some(head)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used)] // a failed setup step should stop the test with its message
    use super::*;
    use std::fs;
    use std::path::Path;

    fn git(dir: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .args(["-c", "user.email=t@example.com", "-c", "user.name=t"])
            .args(args)
            .current_dir(dir)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .expect("run git");
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    /// Commit `text` to `file`; returns the new commit.
    fn commit(dir: &Path, file: &str, text: &str) -> String {
        let path = dir.join(file);
        fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        fs::write(path, text).expect("write");
        git(dir, &["add", "-A"]);
        git(dir, &["commit", "-q", "-m", file]);
        git(dir, &["rev-parse", "HEAD"])
    }

    // A36
    #[test]
    fn behind_only_when_a_later_commit_changed_the_program() {
        let dir = std::env::temp_dir().join(format!("agent-build-stamp-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir); // leftovers from an aborted run
        fs::create_dir_all(&dir).expect("mkdir");
        git(&dir, &["init", "-q"]);
        let source = dir.to_string_lossy().into_owned();
        let built = commit(&dir, "src/main.rs", "1");
        let same = newer_commit(&source, &built);
        commit(&dir, "skill/SKILL.md", "1");
        let skill_only = newer_commit(&source, &built);
        let program = commit(&dir, "crates/core/src/lib.rs", "1");
        let behind = newer_commit(&source, &built);
        let _ = fs::remove_dir_all(&dir); // best effort
        assert_eq!((same, skill_only, behind), (None, None, Some(program)));
    }
}
