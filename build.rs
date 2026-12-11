//! Stamp the binary with the commit it was built from and the checkout it came from, so
//! `agb --version` can name it and a run can tell when that checkout has moved past it.
use std::process::Command;

fn git(dir: &str, args: &[&str]) -> Option<String> {
    let out = Command::new("git").arg("-C").arg(dir).args(args).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn main() {
    let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default();
    let commit = git(&dir, &["rev-parse", "HEAD"]).unwrap_or_default();
    let dirty =
        git(&dir, &["status", "--porcelain", "--", "src", "crates", "Cargo.toml", "Cargo.lock", "skill"]).is_some_and(|s| !s.is_empty());
    println!("cargo:rustc-env=AGB_COMMIT={commit}");
    println!("cargo:rustc-env=AGB_DIRTY={}", if dirty { "1" } else { "" });
    println!("cargo:rustc-env=AGB_SOURCE_DIR={dir}");
    if let Some(git_dir) = git(&dir, &["rev-parse", "--absolute-git-dir"]) {
        println!("cargo:rerun-if-changed={git_dir}/HEAD");
        println!("cargo:rerun-if-changed={git_dir}/index");
    }
}
