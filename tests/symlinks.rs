//! What lies behind a symbolic link in the slot is not the slot's: the sync removes the link itself
//! at most, and never deletes, writes or runs git on the other side.
mod support;

use std::fs;
use std::os::unix::fs::symlink;
use std::path::PathBuf;
use support::*;

const CONFIG: &str = ".agents/agb/config.yaml";

/// A directory outside the repository with files of the same names as `App/`, and one of its own.
fn outside(w: &World) -> PathBuf {
    let dir = w.path("outside");
    for f in ["A.swift", "B.swift", "Own.swift"] {
        write(&dir.join(f), "uncommitted work\n");
    }
    dir
}

/// The slot's `source` of the repository named `app`, when a test has several.
fn slot_of(w: &World, app: &str) -> PathBuf {
    let slots = w.cache().join("slots");
    let of = names(&slots).into_iter().find(|n| n.starts_with(&format!("{app}-")));
    slots.join(of.unwrap_or_default()).join("source")
}

// A4.7
#[test]
fn a_tracked_directory_replaced_by_a_link_leaves_the_files_it_points_to() -> TestResult {
    let w = World::new("link-out");
    let a = repo(&w.path("app"));
    let out = outside(&w);
    fs::rename(a.join("App"), w.path("old"))?;
    symlink(&out, a.join("App"))?;
    build_twice(&w, &a);
    assert_eq!(names(&out), ["A.swift", "B.swift", "Own.swift"]);

    // The directory is back, one of its files really deleted: the slot follows.
    fs::remove_file(a.join("App"))?;
    write(&a.join("App/A.swift"), "let a = 1\n");
    build_twice(&w, &a);
    assert!(!w.slot_src().join("App/B.swift").exists());
    assert_eq!(names(&out), ["A.swift", "B.swift", "Own.swift"]);
    Ok(())
}

// A4.7
#[test]
fn a_directory_moved_within_the_repository_survives_a_link_at_its_old_place() -> TestResult {
    let w = World::new("link-moved");
    // An absolute link reaches the worktree's own files, a relative one the slot's copy of them.
    for (name, absolute) in [("abs", true), ("rel", false)] {
        let a = repo(&w.path(name));
        fs::rename(a.join("App"), a.join("Moved"))?;
        symlink(if absolute { a.join("Moved") } else { PathBuf::from("Moved") }, a.join("App"))?;
        for run in 1..=2 {
            let r = w.build(&a, &[]);
            assert_eq!(r.code(), 0, "{name}, run {run}: {}", r.all());
            assert!(!r.stderr().contains("could not be synced"), "{name}, run {run}: {}", r.all());
            assert_eq!(names(&a.join("Moved")), ["A.swift", "B.swift"], "{name}, run {run}");
            let slot = slot_of(&w, name);
            assert_eq!(snapshot(&slot), snapshot(&a), "{name}, run {run}: the slot equals the worktree");
        }
    }
    Ok(())
}

// A4.7
#[test]
fn two_equal_directories_merged_with_a_relative_link_keep_the_tracked_one_in_the_slot() -> TestResult {
    let w = World::new("link-merged");
    let a = repo(&w.path("app"));
    write(&a.join("Copy/A.swift"), "let a = 1\n");
    write(&a.join("Copy/B.swift"), "let b = 2\n");
    commit_all(&a, "a second copy");
    fs::rename(a.join("App"), w.path("old"))?;
    symlink("Copy", a.join("App"))?;
    build_twice(&w, &a);
    Ok(())
}

// A4.8
#[test]
fn a_declared_input_behind_a_link_is_not_deleted_when_no_longer_declared() -> TestResult {
    let w = World::new("link-declared");
    let a = repo(&w.path("app"));
    let shared = w.path("shared");
    write(&shared.join("One.a"), "one\n");
    write(&shared.join("Two.a"), "two\n");
    write(&a.join(".gitignore"), "Pods/\n"); // CocoaPods' own pattern: it matches a directory, not a link
    write(&a.join(CONFIG), "ignored_inputs:\n  - Pods/One.a\n  - Pods/Two.a\n");
    commit_all(&a, "declare");
    // A relative link leads nowhere from the slot; the sync itself does not fail.
    for target in [shared.clone(), PathBuf::from("../shared")] {
        write(&a.join(CONFIG), "ignored_inputs:\n  - Pods/One.a\n  - Pods/Two.a\n");
        symlink(&target, a.join("Pods"))?;
        build_twice(&w, &a);
        write(&a.join(CONFIG), "ignored_inputs:\n  - Pods/One.a\n");
        build_twice(&w, &a);
        assert_eq!(names(&shared), ["One.a", "Two.a"], "{}", target.display());
        fs::remove_file(a.join("Pods"))?;
    }
    Ok(())
}

// A4.8
#[test]
fn clearing_the_slot_for_another_worktree_removes_an_ignored_link_and_nothing_behind_it() -> TestResult {
    let w = World::new("link-switch");
    let a = repo(&w.path("app"));
    write(&a.join(".gitignore"), "Pods\nTool\n");
    write(&a.join(CONFIG), "ignored_inputs:\n  - Pods\n");
    commit_all(&a, "declare");
    let b = w.path("b");
    git(&a, &["worktree", "add", "-q", "--detach", &b.to_string_lossy()]);
    let shared = repo(&w.path("shared")); // a checkout of its own: the link to it is still only a link
    write(&shared.join("Kit/Kit.a"), "from a\n");
    symlink(&shared, a.join("Pods"))?;
    write(&b.join(CONFIG), "ignored_inputs:\n  - Pods/Kit\n");
    write(&b.join("Pods/Kit/Kit.a"), "from b\n");
    let before = names(&shared);
    assert_eq!(w.build(&a, &[]).code(), 0);
    let made = w.slot_src().join("Tool"); // a link a's own build made
    symlink(&shared, &made)?;
    let r = w.build(&b, &[]);
    assert_eq!(r.code(), 0, "{}", r.all());
    assert!(fs::symlink_metadata(&made).is_err(), "a's link is gone");
    assert_eq!(names(&shared), before);
    assert_eq!(fs::read_to_string(shared.join("Kit/Kit.a"))?, "from a\n");
    let pods = w.slot_src().join("Pods");
    assert!(fs::symlink_metadata(&pods)?.is_dir(), "b's own directory, not a's link");
    assert_eq!(fs::read_to_string(pods.join("Kit/Kit.a"))?, "from b\n");
    Ok(())
}

// A4.11
#[test]
fn a_link_the_worktree_no_longer_has_goes_before_anything_is_written_through_it() -> TestResult {
    let w = World::new("link-stale");
    let a = repo(&w.path("app"));
    write(&a.join("Kept/Kit.a"), "tracked\n");
    write(&a.join("Kept/Other.a"), "tracked\n");
    commit_all(&a, "tracked files");
    let b = w.path("b");
    git(&a, &["worktree", "add", "-q", "--detach", &b.to_string_lossy()]);
    let shared = w.path("shared");
    write(&shared.join("Kit.a"), "shared\n");
    symlink("elsewhere", shared.join("In"))?; // a link of the user's own, reached through the stale one
    let untouched = |when: &str| {
        assert_eq!(names(&shared), ["In", "Kit.a"], "{when}");
        assert_eq!(fs::read_to_string(shared.join("Kit.a")).ok().as_deref(), Some("shared\n"), "{when}");
    };
    let slot_has = |rel: &str, text: &str| assert_eq!(fs::read_to_string(w.slot_src().join(rel)).ok().as_deref(), Some(text), "{rel}");

    // An ignored link a build of a made in the slot, where b has an untracked directory.
    write(&a.join(".gitignore"), "*.generated\nPods\nKept\nGen\n");
    assert_eq!(w.build(&a, &[]).code(), 0);
    symlink(&shared, w.slot_src().join("Pods"))?;
    write(&b.join("Pods/In/Kit.a"), "from b\n");
    write(&b.join("Pods/Kit.a"), "from b\n");
    assert_eq!(w.build(&b, &[]).code(), 0);
    untouched("b's untracked directory");
    slot_has("Pods/Kit.a", "from b\n");

    // A declared link in place of an ignored directory with tracked files; then the directory again.
    write(&a.join(CONFIG), "ignored_inputs:\n  - Kept\n");
    fs::rename(a.join("Kept"), w.path("aside"))?;
    symlink(&shared, a.join("Kept"))?;
    assert_eq!(w.build(&a, &[]).code(), 0);
    fs::remove_file(a.join("Kept"))?;
    write(&a.join("Kept/Kit.a"), "changed\n");
    assert_eq!(w.build(&a, &[]).code(), 0);
    untouched("the tracked directory is back");
    slot_has("Kept/Kit.a", "changed\n");
    assert!(!w.slot_src().join("Kept/Other.a").exists(), "deleted in the worktree");

    // A link a build made in the slot, where the worktree then declares a file of a real directory.
    symlink(&shared, w.slot_src().join("Gen"))?;
    write(&a.join("Gen/Kit.a"), "from a\n");
    write(&a.join(CONFIG), "ignored_inputs:\n  - Gen/Kit.a\n");
    assert_eq!(w.build(&a, &[]).code(), 0);
    untouched("a declared file");
    slot_has("Gen/Kit.a", "from a\n");
    Ok(())
}

// A4.8
#[test]
fn a_declared_input_behind_a_link_within_the_repository_is_mirrored_and_withdrawn() -> TestResult {
    let w = World::new("link-inside");
    let a = repo(&w.path("app"));
    write(&a.join(".gitignore"), "*.a\n");
    write(&a.join("Vendor/README"), "tracked\n");
    write(&a.join(CONFIG), "ignored_inputs:\n  - Pods/One.a\n  - Pods/Two.a\n");
    symlink("Vendor", a.join("Pods"))?;
    commit_all(&a, "a link within");
    write(&a.join("Vendor/One.a"), "one\n");
    write(&a.join("Vendor/Two.a"), "two\n");
    build_twice(&w, &a);
    assert_eq!(names(&w.slot_src().join("Vendor")), ["One.a", "README", "Two.a"]);
    write(&a.join(CONFIG), "ignored_inputs:\n  - Pods/One.a\n");
    build_twice(&w, &a);
    assert_eq!(names(&w.slot_src().join("Vendor")), ["One.a", "README"]);
    Ok(())
}
