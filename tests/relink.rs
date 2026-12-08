//! Products whose run paths point into the slot (SwiftPM's `PackageFrameworks`) load the worktree's
//! own copy, not what another worktree last built into the slot (D10). Real clang, install_name_tool
//! and codesign; the fake xcodebuild builds a tiny macOS app that prints what its dynamic library says.
#![allow(clippy::expect_used)] // test helpers: a failed setup step should stop the test with its message
mod support;

use agent_build_core::slot;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use support::*;

fn products(worktree: &Path) -> PathBuf {
    worktree.join(".agents/agent-build/output/Products")
}

fn app(worktree: &Path) -> PathBuf {
    products(worktree).join("Debug/App.app/App")
}

fn slot_products(w: &World) -> PathBuf {
    w.slot_src().parent().expect("slot root").join("DerivedData/Build/Products")
}

fn says(binary: &Path) -> String {
    let out = Command::new(binary).output().expect("run the app");
    assert!(out.status.success(), "{} failed: {}", binary.display(), String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn rpaths(binary: &Path) -> Vec<String> {
    let out = Command::new("otool").arg("-l").arg(binary).output().expect("otool");
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let lines: Vec<&str> = text.lines().collect();
    lines
        .windows(3)
        .filter(|w| w[0].trim() == "cmd LC_RPATH")
        .filter_map(|w| w[2].trim().strip_prefix("path ").map(|p| p.split(" (offset").next().unwrap_or(p).to_string()))
        .collect()
}

fn signed(path: &Path) -> bool {
    Command::new("codesign").args(["-v", "--strict"]).arg(path).status().expect("codesign").success()
}

fn two_worktrees(w: &World) -> (PathBuf, PathBuf) {
    let a = repo(&w.path("a"));
    let b = w.path("b");
    git(&a, &["worktree", "add", "-q", "-b", "other", &b.to_string_lossy()]);
    (a, b)
}

fn dylib(text: &str) -> Vec<(&'static str, String)> {
    vec![("FAKE_DYLIB", text.to_string())]
}

// A29.2
#[test]
fn the_output_loads_its_own_library_after_another_worktree_builds() -> TestResult {
    let w = World::new("relink");
    let (a, b) = two_worktrees(&w);
    let first = w.build(&a, &dylib("built in a"));
    assert_eq!(first.code(), 0, "{}", first.all());
    let other = w.build(&b, &dylib("built in b"));
    assert_eq!(other.code(), 0, "{}", other.all());

    let slot_app = slot_products(&w).join("Debug/App.app/App");
    assert_eq!(says(&slot_app), "built in b", "the slot holds b's build");
    assert_eq!(says(&app(&a)), "built in a", "a's output loaded the slot's library");
    assert_eq!(says(&app(&b)), "built in b");

    let link = rpaths(&app(&a)).into_iter().find(|p| p.contains("/out/")).expect("a run path to the link");
    let link = PathBuf::from(link.trim_end_matches("/Debug/PackageFrameworks"));
    assert_eq!(fs::read_link(&link)?, products(&a), "the link points at a's output");
    let out = w.slot_src().parent().expect("slot root").join("out");
    assert_eq!(link.parent().expect("out").canonicalize()?, out.canonicalize()?, "the link is not in the slot");
    assert!(signed(&products(&a).join("Debug/App.app")), "a's app is not validly signed");
    let slot_rpaths = rpaths(&slot_app);
    assert!(
        slot_rpaths.iter().any(|p| p.ends_with("/DerivedData/Build/Products/Debug/PackageFrameworks")),
        "the slot's own copy was changed: {slot_rpaths:?}"
    );
    assert!(!products(&a).parent().expect("output").join(".staging").exists());
    Ok(())
}

// A29.3
#[test]
fn nothing_changes_when_the_run_path_finds_nothing_in_the_slot() -> TestResult {
    let w = World::new("relink-static");
    let a = repo(&w.path("a"));
    let run = w.build(&a, &dylib("-"));
    assert_eq!(run.code(), 0, "{}", run.all());
    let slot_app = slot_products(&w).join("Debug/App.app/App");
    assert_eq!(fs::read(app(&a))?, fs::read(&slot_app)?, "the output's copy differs from the slot's");
    assert!(!w.slot_src().parent().expect("slot root").join("out").exists(), "a link was made for nothing");
    assert!(!run.stderr().contains("rpath"), "{}", run.all());

    let plain = w.build(&a, &[("FAKE_PRODUCT", "a".to_string())]); // no Mach-O at all
    assert_eq!(plain.code(), 0, "{}", plain.all());
    assert_eq!(fs::read_to_string(app(&a))?, "a\n");
    Ok(())
}

// A29.4
#[test]
fn a_failed_relink_hands_over_no_products() -> TestResult {
    let w = World::new("relink-blocked");
    let a = repo(&w.path("a"));
    let warm = w.build(&a, &dylib("-")); // makes the slot, so the link's place can be taken
    assert_eq!(warm.code(), 0, "{}", warm.all());
    let root = w.slot_src().parent().expect("slot root").to_path_buf();
    let slot = slot::slot_paths(root.parent().expect("slots").parent().expect("cache"), &root.file_name().expect("name").to_string_lossy());
    write(&slot.out_link(&a.to_string_lossy()), "in the way\n");
    let run = w.build(&a, &dylib("built in a"));
    assert!(run.stderr().contains("agb: cannot copy the products"), "{}", run.all());
    assert!(run.stderr().contains("in the way"), "{}", run.all());
    assert!(!run.stderr().contains("agb: products="), "{}", run.all());
    assert!(!products(&a).parent().expect("output").join(".staging").exists(), "a half-changed copy was left behind");
    Ok(())
}
