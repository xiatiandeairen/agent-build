//! A slot that git was cut off in heals on the next run: lock files a killed git left are removed,
//! other damage makes the slot again once, git started during the sync holds the slot like
//! xcodebuild, and no git starts in the slot after a signal.
#![allow(clippy::expect_used)] // test helpers: a failed setup step should stop the test with its message
mod support;

use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};
use support::*;

/// A worktree with a submodule, built once; then both move to new commits, so the next run has to
/// check out the slot and its submodule.
fn moved_with_submodule(w: &World) -> PathBuf {
    let lib = repo(&w.path("lib"));
    let wt = repo(&w.path("app"));
    git(&wt, &["submodule", "add", "-q", &lib.to_string_lossy(), "Lib"]);
    commit_all(&wt, "submodule");
    let r = w.build(&wt, &[]);
    assert_eq!(r.code(), 0, "{}", r.all());
    write(&wt.join("Lib/App/A.swift"), "let a = 20\n");
    commit_all(&wt.join("Lib"), "lib moved");
    write(&wt.join("App/A.swift"), "let a = 10\n");
    commit_all(&wt, "app moved");
    wt
}

fn assert_synced(w: &World, wt: &Path, label: &str) {
    let slot = w.slot_src();
    assert_eq!(git(&slot, &["rev-parse", "HEAD"]), git(wt, &["rev-parse", "HEAD"]), "{label}");
    assert_eq!(snapshot(wt), snapshot(&slot), "{label}: slot differs from worktree");
}

fn inode(path: &Path) -> u64 {
    fs::metadata(path).expect("stat").ino()
}

// A4.3
#[test]
fn lock_files_a_killed_git_left_are_removed_without_making_the_slot_again() {
    let cases: [(&str, &str); 4] = [
        ("index.lock", ".git/index.lock"),
        ("HEAD.lock", ".git/HEAD.lock"),
        ("a branch's lock", ".git/refs/heads/main.lock"),
        ("the submodule's index.lock", "Lib/.git/index.lock"),
    ];
    for (label, lock) in cases {
        let w = World::new("stalelock");
        let wt = moved_with_submodule(&w);
        let slot = w.slot_src();
        write(&slot.join(lock), "");
        let before = inode(&slot.join(".git"));
        let r = w.build(&wt, &[]);
        assert_eq!(r.code(), 0, "{label}: {}", r.all());
        assert!(!r.stderr().contains("making it again"), "{label}: the slot was made again: {}", r.all());
        assert_eq!(inode(&slot.join(".git")), before, "{label}: the slot was cloned again");
        assert!(!slot.join(lock).exists(), "{label}: the lock file is still there");
        assert_synced(&w, &wt, label);
    }
}

// A4.3
#[test]
fn a_leftover_index_lock_does_not_stop_putting_back_a_file_at_the_same_commit() {
    let w = World::new("restorelock");
    let wt = repo(&w.path("app"));
    write(&wt.join("App/A.swift"), "let a = 10\n"); // uncommitted: the slot gets it
    assert_eq!(w.build(&wt, &[]).code(), 0);
    git(&wt, &["checkout", "-q", "App/A.swift"]); // gone again: the slot has to put HEAD's back
    write(&w.slot_src().join(".git/index.lock"), "");
    let r = w.build(&wt, &[]);
    assert_eq!(r.code(), 0, "{}", r.all());
    assert_synced(&w, &wt, "restored");
}

/// Leaves the slot as a power cut or a disk error can: an index cut short, or HEAD's objects gone.
fn damage(slot: &Path, how: &str) {
    match how {
        "truncated index" => fs::write(slot.join(".git/index"), b"").expect("truncate index"),
        "lost objects" => {
            for e in fs::read_dir(slot.join(".git/objects")).expect("objects") {
                let p = e.expect("entry").path();
                if p.is_dir() { fs::remove_dir_all(&p) } else { fs::remove_file(&p) }.expect("rm object");
            }
        }
        _ => unreachable!("{how}"),
    }
}

// A4.4
#[test]
fn damage_sync_cannot_repair_makes_the_slot_again_once() {
    for how in ["truncated index", "lost objects"] {
        let w = World::new("damage");
        let wt = repo(&w.path("app"));
        assert_eq!(w.build(&wt, &[]).code(), 0);
        damage(&w.slot_src(), how); // same commit: nothing makes the slot check out again
        let r = w.build(&wt, &[]);
        assert_eq!(r.code(), 0, "{how}: {}", r.all());
        assert_synced(&w, &wt, how);
        let again = w.build(&wt, &[]);
        assert!(!again.stderr().contains("making it again"), "{how}: made again on every run: {}", again.all());
    }
}

// A4.4
#[test]
fn a_read_only_directory_in_the_slot_does_not_stop_making_it_again() {
    let w = World::new("readonly");
    let wt = repo(&w.path("app"));
    assert_eq!(w.build(&wt, &[]).code(), 0);
    let slot = w.slot_src();
    let ro = slot.join("cache.generated/pkg"); // git-ignored, as a tool's own cache would be
    write(&ro.join("f"), "x\n");
    fs::set_permissions(&ro, fs::Permissions::from_mode(0o555)).expect("chmod");
    damage(&slot, "truncated index");
    let r = w.build(&wt, &[]);
    assert_eq!(r.code(), 0, "{}", r.all());
    assert!(r.stderr().contains("making it again, so this build starts cold"), "{}", r.all());
    assert_synced(&w, &wt, "read-only directory");
}

/// A git config whose filter takes `secs` seconds per file, so a checkout of a `*.slow` file in the
/// slot is still running (holding the slot's `index.lock`) when the test acts. Each run of the
/// filter appends its directory to `<name>-runs`.
fn slow_checkout(w: &World, name: &str, secs: u32) -> Vec<(&'static str, String)> {
    let runs = w.path(&format!("{name}-runs"));
    let script = w.path(&format!("{name}-smudge.sh"));
    write(&script, &format!("#!/bin/sh\npwd >> '{}'\nsleep {secs}\ncat\n", runs.display()));
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).expect("chmod");
    let config = w.path(&format!("{name}.gitconfig"));
    write(&config, &format!("[filter \"slow\"]\n\tsmudge = {}\n", script.display()));
    vec![("GIT_CONFIG_GLOBAL", config.to_string_lossy().into_owned())]
}

fn wait_for_lines(path: &Path, n: usize) {
    let start = Instant::now();
    while fs::read_to_string(path).map_or(0, |s| s.lines().count()) < n {
        assert!(start.elapsed() < Duration::from_secs(20), "timed out waiting for {}", path.display());
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn kill(pid: u32, sig: &str) {
    assert!(Command::new("kill").args([sig, &pid.to_string()]).status().expect("kill").success());
}

/// The worktree moves to a commit with a `*.slow` file, so the slot's checkout runs the filter.
fn add_slow_file(wt: &Path) {
    write(&wt.join(".gitattributes"), "*.slow filter=slow\n");
    write(&wt.join("App/big.slow"), "slow\n");
    commit_all(wt, "slow file");
}

// A4.5
#[test]
fn a_git_left_running_by_a_killed_agb_keeps_the_slot_until_it_exits() {
    let w = World::new("orphangit");
    let wt = repo(&w.path("app"));
    assert_eq!(w.build(&wt, &[]).code(), 0);
    add_slow_file(&wt);
    let child = w.spawn(&wt, &slow_checkout(&w, "slow", 3));
    wait_for_lines(&w.path("slow-runs"), 1); // the slot's checkout is under way
    let pid = child.id();
    kill(pid, "-KILL"); // agb only: its git goes on
    let _ = child.wait_with_output();
    let r = w.build(&wt, &[]);
    assert_eq!(r.code(), 0, "took the slot from the running git: {}", r.all());
    assert!(r.stderr().contains(&format!("waiting for the slot: pid {pid}")), "{}", r.all());
    assert_synced(&w, &wt, "after the leftover git");
}

// A4.6
#[test]
fn after_sigterm_no_git_starts_in_the_slot() {
    let w = World::new("termgit");
    let wt = moved_with_submodule(&w);
    let lib = wt.join("Lib");
    add_slow_file(&lib); // the submodule's checkout comes second and runs the filter too
    add_slow_file(&wt);
    let child = w.spawn(&wt, &slow_checkout(&w, "slow", 2));
    wait_for_lines(&w.path("slow-runs"), 1); // the slot's own checkout is under way
    kill(child.id(), "-TERM"); // agb only, the running git does not get it
    let r = Run(child.wait_with_output().expect("wait"));
    assert_eq!(r.code(), 143, "{}", r.all());
    let runs = fs::read_to_string(w.path("slow-runs")).expect("runs");
    assert_eq!(runs.lines().count(), 1, "a git started in the slot after SIGTERM: {runs}");
    let next = w.build(&wt, &[]);
    assert_eq!(next.code(), 0, "{}", next.all());
    assert_synced(&w, &wt, "after SIGTERM");
}
