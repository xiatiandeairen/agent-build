//! Checkouts and build scripts a symbolic link in the slot leads to (see symlinks.rs): the sync runs
//! no git there and leaves their files as they are.
mod support;

use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use support::*;

fn old() -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000)
}

fn set_old(file: &Path) -> std::io::Result<()> {
    fs::File::options().write(true).open(file)?.set_modified(old())
}

// A4.9
#[test]
fn submodules_reached_through_a_link_are_not_synced_or_cleared() -> TestResult {
    let w = World::new("link-submodules");
    let sdk = repo(&w.path("sdk"));
    write(&sdk.join("Cargo.toml"), "[package]\nname = \"sdk\"\n");
    write(&sdk.join("build.rs"), "fn main() {}\n");
    commit_all(&sdk, "a crate");
    let a = repo(&w.path("app"));
    git(&a, &["submodule", "add", "-q", &sdk.to_string_lossy(), "External/SDK"]);
    commit_all(&a, "submodule");
    let b = w.path("b");
    git(&a, &["worktree", "add", "-q", "--detach", &b.to_string_lossy()]);
    // b shares one External directory instead of initialising its own: a's submodule, whose `.git`
    // is a file, or a plain clone, whose `.git` is a directory.
    git(&w.root, &["clone", "-q", &sdk.to_string_lossy(), "shared/SDK"]);
    fs::remove_dir(b.join("External/SDK"))?;
    fs::remove_dir(b.join("External"))?;
    for external in [a.join("External"), w.path("shared")] {
        let checkout = external.join("SDK");
        write(&checkout.join("Local.generated"), "ignored, made by hand\n");
        write(&checkout.join("App/A.swift"), "let a = 100\n");
        let lock = PathBuf::from(git(&checkout, &["rev-parse", "--absolute-git-dir"])).join("refs/heads/x.lock");
        write(&lock, "");
        let script = checkout.join("build.rs");
        set_old(&script)?;
        assert_eq!(w.build(&a, &[]).code(), 0, "the slot changes hands before each round");
        write(&w.slot_src().join("Left.generated"), "cleared for b, so build scripts rerun\n");
        set_old(&script)?;
        symlink(&external, b.join("External"))?;
        for run in 1..=2 {
            let r = w.build(&b, &[]);
            assert_eq!(r.code(), 0, "{}, run {run}: {}", external.display(), r.all());
            assert_eq!(fs::read_link(w.slot_src().join("External"))?, external);
            assert_eq!(fs::read_to_string(checkout.join("Local.generated"))?, "ignored, made by hand\n");
            assert_eq!(fs::read_to_string(checkout.join("App/A.swift"))?, "let a = 100\n");
            assert!(lock.exists(), "a lock another git may hold");
            assert_eq!(fs::metadata(&script)?.modified()?, old(), "a build script's time");
        }
        fs::remove_file(b.join("External"))?;
        fs::remove_file(lock)?;
    }
    Ok(())
}

// A4.9
#[test]
fn a_submodule_that_was_a_link_for_a_while_is_not_synced_into_what_it_pointed_to() -> TestResult {
    let w = World::new("link-was-submodule");
    let sdk = repo(&w.path("sdk"));
    git(&w.root, &["clone", "-q", &sdk.to_string_lossy(), "checkout"]);
    let checkout = w.path("checkout");
    git(&checkout, &["checkout", "-q", "-b", "work"]);
    write(&checkout.join("App/A.swift"), "let a = 100\n");
    commit_all(&checkout, "local work");
    write(&checkout.join("App/A.swift"), "let a = 101\n");
    write(&checkout.join("New.swift"), "untracked\n");
    let state = |dir: &Path| (git(dir, &["symbolic-ref", "HEAD"]), git(dir, &["rev-parse", "HEAD"]), git(dir, &["status", "--porcelain"]));
    let before = state(&checkout);
    let a = repo(&w.path("app"));
    git(&a, &["submodule", "add", "-q", &sdk.to_string_lossy(), "SDK"]);
    commit_all(&a, "submodule");

    // Worked on locally through a link, also in the index; then either undone, or the sources taken in.
    for undone in [true, false] {
        git(&a, &["rm", "-q", "--cached", "SDK"]);
        fs::rename(a.join("SDK"), w.path("aside"))?;
        symlink(&checkout, a.join("SDK"))?;
        for run in 1..=2 {
            assert_eq!(w.build(&a, &[]).code(), 0, "undone={undone}, run {run}");
            assert_eq!(fs::read_link(w.slot_src().join("SDK"))?, checkout);
        }
        fs::remove_file(a.join("SDK"))?;
        if undone {
            fs::rename(w.path("aside"), a.join("SDK"))?;
            git(&a, &["reset", "-q"]);
        }
        write(&a.join("SDK/App/A.swift"), "let a = 7\n");
        for run in 1..=2 {
            assert_eq!(w.build(&a, &[]).code(), 0, "undone={undone}, run {run}");
            assert!(!fs::symlink_metadata(w.slot_src().join("SDK"))?.file_type().is_symlink());
            assert_eq!(fs::read_to_string(w.slot_src().join("SDK/App/A.swift"))?, "let a = 7\n", "undone={undone}, run {run}");
        }
        assert_eq!(state(&checkout), before, "undone={undone}");
        assert_eq!(fs::read_to_string(checkout.join("App/A.swift"))?, "let a = 101\n", "undone={undone}");
    }
    Ok(())
}

// A4.9
#[test]
fn submodules_behind_a_relative_link_follow_where_it_leads() -> TestResult {
    let w = World::new("link-relative-submodule");
    let sdk = repo(&w.path("sdk"));
    let a = repo(&w.path("app"));
    git(&a, &["submodule", "add", "-q", &sdk.to_string_lossy(), "External/SDK"]);
    write(&a.join("External/README"), "keeps the directory\n");
    commit_all(&a, "submodule");
    // Within the repository the slot has its own copy of what the link leads to: still synced.
    fs::rename(a.join("External"), a.join("Moved"))?;
    symlink("Moved", a.join("External"))?;
    for text in ["let a = 1\n", "let a = 2\n"] {
        write(&a.join("External/SDK/App/A.swift"), text);
        assert_eq!(w.build(&a, &[]).code(), 0);
        assert_eq!(fs::read_to_string(w.slot_src().join("External/SDK/App/A.swift"))?, text);
    }
    // Out of the repository it leads nowhere from the slot; the sync itself does not fail.
    fs::remove_file(a.join("External"))?;
    fs::rename(a.join("Moved"), w.path("aside"))?;
    git(&w.root, &["clone", "-q", &sdk.to_string_lossy(), "elsewhere/SDK"]);
    symlink("../elsewhere", a.join("External"))?;
    for run in 1..=2 {
        let r = w.build(&a, &[]);
        assert_eq!(r.code(), 0, "run {run}: {}", r.all());
        assert_eq!(fs::read_link(w.slot_src().join("External"))?, Path::new("../elsewhere"));
    }
    assert_eq!(git(&w.path("elsewhere/SDK"), &["status", "--porcelain"]), "");
    Ok(())
}

// A4.10
#[test]
fn a_build_script_behind_a_link_keeps_its_modification_time() -> TestResult {
    let w = World::new("link-build-script");
    let a = repo(&w.path("app"));
    write(&a.join("kit/Cargo.toml"), "[package]\nname = \"kit\"\n");
    write(&a.join("kit/build.rs"), "fn main() {}\n");
    commit_all(&a, "a crate");
    fs::rename(a.join("kit"), w.path("kit"))?;
    symlink(w.path("kit"), a.join("kit"))?;
    let script = w.path("kit/build.rs");
    set_old(&script)?;
    build_twice(&w, &a);
    assert_eq!(fs::metadata(&script)?.modified()?, old());
    // Nor when the script alone is a link.
    fs::remove_file(a.join("kit"))?;
    write(&a.join("kit/Cargo.toml"), "[package]\nname = \"kit\"\n");
    symlink(&script, a.join("kit/build.rs"))?;
    fs::remove_dir_all(w.cache())?;
    build_twice(&w, &a);
    assert_eq!(fs::metadata(&script)?.modified()?, old());
    // Nor when it is in a linked directory, or named by a path out of the repository.
    fs::remove_file(a.join("kit/build.rs"))?;
    symlink(w.path("kit"), a.join("kit/scripts"))?;
    for build in ["scripts/build.rs".to_string(), script.to_string_lossy().into_owned()] {
        write(&a.join("kit/Cargo.toml"), &format!("[package]\nname = \"kit\"\nbuild = \"{build}\"\n"));
        fs::remove_dir_all(w.cache())?;
        build_twice(&w, &a);
        assert_eq!(fs::metadata(&script)?.modified()?, old(), "{build}");
    }
    fs::remove_dir_all(a.join("kit"))?;
    symlink(w.path("kit"), a.join("kit"))?;
    // Without a manifest there either, the sync does not stop at the missing file.
    fs::rename(w.path("kit/Cargo.toml"), w.path("Cargo.toml"))?;
    fs::remove_dir_all(w.cache())?;
    build_twice(&w, &a);
    Ok(())
}

// A4.10
#[test]
fn a_build_script_behind_a_link_within_the_repository_still_reruns() -> TestResult {
    let w = World::new("link-build-script-inside");
    let a = repo(&w.path("app"));
    write(&a.join("kit/Cargo.toml"), "[package]\nname = \"kit\"\n");
    write(&a.join("kit/build.rs"), "fn main() {}\n");
    commit_all(&a, "a crate");
    fs::rename(a.join("kit"), a.join("moved"))?;
    symlink("moved", a.join("kit"))?;
    assert_eq!(w.build(&a, &[]).code(), 0);
    let script = w.slot_src().join("moved/build.rs");
    set_old(&script)?;
    fs::remove_file(w.slot_src().with_file_name("synced_for"))?; // without it, build scripts rerun
    assert_eq!(w.build(&a, &[]).code(), 0);
    assert!(fs::metadata(&script)?.modified()? > old());
    Ok(())
}

// A4.10
#[test]
fn a_build_script_in_a_checkout_linked_and_declared_in_a_submodules_place_keeps_its_time() -> TestResult {
    let w = World::new("link-declared-submodule");
    let sdk = repo(&w.path("sdk"));
    write(&sdk.join("Cargo.toml"), "[package]\nname = \"sdk\"\n");
    write(&sdk.join("build.rs"), "fn main() {}\n");
    commit_all(&sdk, "a crate");
    git(&w.root, &["clone", "-q", &sdk.to_string_lossy(), "checkout"]);
    let script = w.path("checkout/build.rs");
    set_old(&script)?;
    let a = repo(&w.path("app"));
    git(&a, &["submodule", "add", "-q", &sdk.to_string_lossy(), "SDK"]);
    write(&a.join(".agents/agb/config.yaml"), "ignored_inputs:\n  - SDK\n");
    commit_all(&a, "submodule");
    fs::rename(a.join("SDK"), w.path("aside"))?;
    symlink(w.path("checkout"), a.join("SDK"))?;
    for run in 1..=2 {
        let r = w.build(&a, &[]);
        assert_eq!(r.code(), 0, "run {run}: {}", r.all());
        assert_eq!(fs::metadata(&script)?.modified()?, old(), "run {run}");
    }
    Ok(())
}
