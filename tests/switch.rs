//! Switching worktrees: the slot keeps git-ignored files only while the same worktree builds in a
//! row; on a switch, those the project did not declare are removed, in submodules too.
#![allow(clippy::expect_used)] // test helpers: a failed setup step should stop the test with its message
mod support;

use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use support::*;

const DECLARED: &str = "ignored_inputs:\n  - App/Shared.generated\n  - Vendor/Keep/Core.xcframework\n  - External/SDK/Keep.xcframework\n";

/// What a build of A leaves in the slot: ignored files nobody declared, in the repository and in its submodule.
const LEFT_BY_A: [&str; 5] =
    ["App/Bindings.generated", "venv/bin/python", "Vendor/Other/stale.a", "External/SDK/build/out.o", "External/SDK/Old.xcframework/Old"];

/// Two worktrees of one app whose submodule `External/SDK` ignores its binaries.
fn two_worktrees(w: &World) -> (PathBuf, PathBuf) {
    let sdk = repo(&w.path("sdk"));
    write(&sdk.join(".gitignore"), "*.xcframework/\nbuild/\n");
    commit_all(&sdk, "ignore binaries");
    let a = repo(&w.path("app"));
    write(&a.join(".gitignore"), "*.generated\nvenv/\nVendor/\n");
    write(&a.join(".agents/agent-build/config.yaml"), DECLARED);
    git(&a, &["submodule", "add", "-q", &sdk.to_string_lossy(), "External/SDK"]);
    commit_all(&a, "submodule, ignores, declared inputs");
    let b = w.path("b");
    git(&a, &["worktree", "add", "-q", "--detach", &b.to_string_lossy()]);
    git(&b, &["submodule", "update", "-q", "--init"]);
    (a, b)
}

/// Writes the declared inputs into `wt`; the unchanged ones get the same modification time in every worktree.
fn declare(wt: &Path, changed: &str) {
    let same = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
    for (rel, text) in [("Vendor/Keep/Core.xcframework/Core", "core\n"), ("External/SDK/Keep.xcframework/Keep", "keep\n")] {
        write(&wt.join(rel), text);
        fs::File::options().write(true).open(wt.join(rel)).expect("open").set_modified(same).expect("set mtime");
    }
    write(&wt.join("App/Shared.generated"), changed);
}

fn ctime(p: &Path) -> (i64, i64) {
    let m = fs::metadata(p).expect("metadata");
    (m.ctime(), m.ctime_nsec())
}

// A30
#[test]
fn undeclared_ignored_files_are_cleared_when_another_worktree_builds() -> TestResult {
    let w = World::new("switch");
    let (a, b) = two_worktrees(&w);
    declare(&a, "from a\n");
    assert_eq!(w.build(&a, &[]).code(), 0);
    let slot = w.slot_src();
    for rel in LEFT_BY_A {
        write(&slot.join(rel), "made by a's build\n");
    }

    // The same worktree again: what its own build made stays, so its next build is incremental.
    let r = w.build(&a, &[]);
    assert_eq!(r.code(), 0, "{}", r.all());
    for rel in LEFT_BY_A {
        assert!(slot.join(rel).exists(), "{rel} was removed although the same worktree built again");
    }

    // Another worktree: only its clean checkout and its declared inputs.
    declare(&b, "from b\n");
    let kept = ["Vendor/Keep/Core.xcframework/Core", "External/SDK/Keep.xcframework/Keep"];
    let before: Vec<_> = kept.iter().map(|k| ctime(&slot.join(k))).collect();
    let r = w.build(&b, &[]);
    assert_eq!(r.code(), 0, "{}", r.all());
    for rel in LEFT_BY_A {
        assert!(!slot.join(rel).exists(), "{rel}, left by a's build, is still in the slot for b");
    }
    for rel in ["venv", "Vendor/Other", "External/SDK/build", "External/SDK/Old.xcframework"] {
        assert!(!slot.join(rel).exists(), "{rel} is still in the slot");
    }
    assert_eq!(fs::read_to_string(slot.join("App/Shared.generated"))?, "from b\n");
    let after: Vec<_> = kept.iter().map(|k| ctime(&slot.join(k))).collect();
    assert_eq!(after, before, "declared inputs that did not change were removed or rewritten");
    assert_eq!(snapshot(&slot), snapshot(&b));

    // An ignored file b did not declare is missing in the slot, and named as a line to declare it.
    write(&b.join("App/Bindings.generated"), "b's own\n");
    let r = w.build(&b, &[("FAKE_ERROR", "App/Bindings.generated".to_string()), ("FAKE_EXIT", "65".to_string())]);
    assert_eq!(r.code(), 65, "{}", r.all());
    assert!(r.stderr().contains("run again:\nignored_inputs:\n  - App/Bindings.generated\n"), "{}", r.all());
    Ok(())
}

// A30.2
#[test]
fn a_switch_cut_short_still_clears_on_the_next_run() -> TestResult {
    let w = World::new("switch-cut");
    let (a, b) = two_worktrees(&w);
    declare(&a, "from a\n");
    assert_eq!(w.build(&a, &[]).code(), 0);
    let slot = w.slot_src();
    write(&slot.join("venv/bin/python"), "made by a's build\n");

    // b's sync fails after it started changing the slot (a declared input it cannot read).
    declare(&b, "from b\n");
    let unreadable = b.join("App/Shared.generated");
    fs::set_permissions(&unreadable, std::os::unix::fs::PermissionsExt::from_mode(0o000))?;
    let r = w.build(&b, &[]);
    assert_eq!(r.code(), 125, "{}", r.all());
    fs::set_permissions(&unreadable, std::os::unix::fs::PermissionsExt::from_mode(0o644))?;

    // a builds next: the slot is no longer a's alone, so it is cleared although a was the last to finish.
    write(&slot.join("venv/bin/python"), "left over\n");
    assert_eq!(w.build(&a, &[]).code(), 0);
    assert!(!slot.join("venv").exists(), "a half-done switch left ignored files behind");
    Ok(())
}

// A30.3
#[test]
fn nested_repositories_are_still_not_synced_nor_removed() -> TestResult {
    let w = World::new("switch-nested");
    let (a, b) = two_worktrees(&w);
    for wt in [&a, &b] {
        write(&wt.join(".gitignore"), "*.generated\nvenv/\nVendor/\nGen/\n");
    }
    assert_eq!(w.build(&a, &[]).code(), 0);
    let slot = w.slot_src();
    // An ignored repository of its own in the slot: git does not list it as ignored, so it is not cleared.
    let tool = repo(&slot.join("Gen"));
    // b's own nested repository is a separate repository (N14): not synced.
    repo(&b.join("Other"));
    assert_eq!(w.build(&b, &[]).code(), 0);
    assert!(tool.join(".git").exists() && tool.join("App/A.swift").exists(), "a separate repository in the slot was removed");
    assert!(!slot.join("Other").exists(), "b's nested repository was synced");
    Ok(())
}

// A30.6
#[test]
fn generated_paths_the_project_keeps_survive_a_switch_untouched() -> TestResult {
    let w = World::new("switch-keep");
    let (a, b) = two_worktrees(&w);
    let config = format!("{DECLARED}keep_generated:\n  - venv\n  - External/SDK/Old.xcframework\n");
    for wt in [&a, &b] {
        write(&wt.join(".agents/agent-build/config.yaml"), &config);
    }
    declare(&a, "from a\n");
    assert_eq!(w.build(&a, &[]).code(), 0);
    let slot = w.slot_src();
    for rel in LEFT_BY_A {
        write(&slot.join(rel), "made by a's build\n");
    }
    let kept = ["venv/bin/python", "External/SDK/Old.xcframework/Old"];
    let before: Vec<_> = kept.iter().map(|k| (ctime(&slot.join(k)), fs::metadata(slot.join(k)).map(|m| m.ino()).ok())).collect();

    declare(&b, "from b\n");
    let r = w.build(&b, &[]);
    assert_eq!(r.code(), 0, "{}", r.all());
    let after: Vec<_> = kept.iter().map(|k| (ctime(&slot.join(k)), fs::metadata(slot.join(k)).map(|m| m.ino()).ok())).collect();
    assert_eq!(after, before, "a kept path was removed, rewritten or copied");
    for rel in ["App/Bindings.generated", "Vendor/Other/stale.a", "External/SDK/build/out.o"] {
        assert!(!slot.join(rel).exists(), "{rel} is not kept, yet it survived the switch");
    }
    let line = r.stderr().lines().find(|l| l.starts_with("agb: kept 2 generated paths made by ")).map(String::from).unwrap_or_default();
    assert!(line.contains("/app's build") && line.ends_with(": venv, External/SDK/Old.xcframework"), "{}", r.all());

    // The same worktree again: nothing changes hands, so nothing is reported.
    let r = w.build(&b, &[]);
    assert_eq!(r.code(), 0, "{}", r.all());
    assert!(!r.stderr().contains("agb: kept"), "{}", r.all());
    Ok(())
}
