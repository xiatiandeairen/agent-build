//! Directories the worktree no longer has. Git keeps no record of directories, cargo reads them:
//! `members = ["crates/*"]` takes every directory there for a crate.
#![allow(clippy::expect_used)] // test helpers: a failed setup step should stop the test with its message
mod support;

use std::fs;
use std::path::{Path, PathBuf};
use support::cargo as agb;
use support::*;

/// A crate whose build script writes a git-ignored file into its source tree, once.
fn kit(dir: &Path, name: &str) {
    write(&dir.join("Cargo.toml"), &format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n"));
    write(
        &dir.join("build.rs"),
        "fn main() {\n    println!(\"cargo:rerun-if-changed=build.rs\");\n    std::fs::write(\"src/made.gen.rs\", \"\").unwrap();\n}\n",
    );
    write(&dir.join("src/lib.rs"), "#[path = \"made.gen.rs\"]\npub mod made;\n");
}

/// A workspace that takes every directory of `crates/`; its program prints how many there are.
fn workspace(dir: &Path) -> PathBuf {
    fs::create_dir_all(dir).expect("mkdir");
    git(dir, &["init", "-q"]);
    write(&dir.join(".gitignore"), "target/\nCargo.lock\n*.gen.rs\n");
    write(&dir.join("Cargo.toml"), "[workspace]\nresolver = \"2\"\nmembers = [\"crates/*\"]\n");
    kit(&dir.join("crates/app"), "app");
    write(&dir.join("crates/app/src/main.rs"), "fn main() { println!(\"{}\", std::fs::read_dir(\"crates\").unwrap().count()); }\n");
    kit(&dir.join("crates/kit"), "kit");
    commit_all(dir, "start");
    dir.to_path_buf()
}

fn worktree(of: &Path, at: PathBuf) -> PathBuf {
    git(of, &["worktree", "add", "-q", "--detach", &at.to_string_lossy()]);
    at
}

/// Builds every member, then asks the program how many directories `crates/` has.
fn crates(w: &World, dir: &Path, when: &str) -> String {
    let built = agb(w, dir, &["build", "--workspace"], &[]);
    assert_eq!(built.code(), 0, "{when}: {}", built.all());
    let r = agb(w, dir, &["run", "-p", "app"], &[]);
    assert_eq!(r.code(), 0, "{when}: {}", r.all());
    r.stdout().trim().to_string()
}

// A30.10
#[test]
fn a_crate_deleted_or_moved_leaves_nothing_in_the_slot() -> TestResult {
    let w = World::new("crate-gone");
    let a = workspace(&w.path("a"));
    let b = worktree(&a, w.path("b"));
    assert_eq!(crates(&w, &a, "both crates"), "2");
    fs::remove_dir_all(a.join("crates/kit"))?;
    assert_eq!(crates(&w, &a, "deleted, not committed"), "1");
    assert_eq!(crates(&w, &b, "a worktree that has it"), "2");
    assert_eq!(crates(&w, &a, "back"), "1");
    git(&a, &["checkout", "-q", "--", "crates/kit"]);
    assert_eq!(crates(&w, &a, "restored"), "2");
    fs::rename(a.join("crates/kit"), a.join("crates/moved"))?;
    assert_eq!(crates(&w, &a, "moved, not committed"), "2");
    commit_all(&a, "moved");
    assert_eq!(crates(&w, &a, "moved and committed"), "2");
    kit(&a.join("crates/new/deep"), "deep");
    kit(&a.join("crates/new"), "new");
    assert_eq!(crates(&w, &a, "a new crate, not committed"), "3");
    assert_eq!(crates(&w, &b, "a clean worktree after it"), "2");
    fs::remove_dir_all(a.join("crates/moved"))?;
    fs::remove_dir_all(a.join("crates/new"))?;
    commit_all(&a, "gone");
    assert_eq!(crates(&w, &a, "deleted and committed"), "1");
    // Committed and deleted again before the slot saw it: the sync puts it there and takes it away.
    kit(&a.join("crates/late"), "late");
    commit_all(&a, "late");
    fs::remove_dir_all(a.join("crates/late"))?;
    assert_eq!(crates(&w, &a, "never built"), "1");
    Ok(())
}

// A30.10
#[test]
fn a_crate_that_is_or_was_in_a_submodule_leaves_nothing_either() -> TestResult {
    let w = World::new("submodule-gone");
    let lib = w.path("lib");
    fs::create_dir_all(&lib)?;
    git(&lib, &["init", "-q"]);
    write(&lib.join(".gitignore"), "*.gen.rs\n");
    kit(&lib, "sub");
    commit_all(&lib, "a crate");
    let a = workspace(&w.path("a"));
    git(&a, &["submodule", "add", "-q", &lib.to_string_lossy(), "crates/sub"]);
    commit_all(&a, "submodule");
    assert_eq!(crates(&w, &a, "with the submodule"), "3");
    git(&a, &["mv", "crates/sub", "crates/moved"]);
    assert_eq!(crates(&w, &a, "moved, not committed"), "3");
    git(&a, &["rm", "-qf", "crates/moved"]);
    assert_eq!(crates(&w, &a, "removed, not committed"), "2");
    Ok(())
}

// A30.10
#[test]
fn a_directory_the_worktree_still_has_goes_when_it_goes_there() -> TestResult {
    let w = World::new("leftover");
    let a = workspace(&w.path("a"));
    assert_eq!(crates(&w, &a, "both crates"), "2");
    // Deleted in git while an ignored file stays behind: cargo fails in the worktree too.
    write(&a.join("crates/kit/src/made.gen.rs"), "");
    git(&a, &["rm", "-rq", "crates/kit"]);
    commit_all(&a, "gone");
    assert_eq!(agb(&w, &a, &["build"], &[]).code(), 101, "as cargo in the worktree");
    fs::remove_dir_all(a.join("crates/kit"))?;
    assert_eq!(crates(&w, &a, "the leftover removed"), "1");
    // Deleted in two commits, built in between.
    kit(&a.join("crates/late"), "late");
    write(&a.join("crates/late/README"), "x\n");
    commit_all(&a, "a crate");
    assert_eq!(crates(&w, &a, "with it"), "2");
    git(&a, &["rm", "-rq", "crates/late/Cargo.toml", "crates/late/build.rs", "crates/late/src"]);
    commit_all(&a, "half gone");
    assert_eq!(agb(&w, &a, &["build"], &[]).code(), 101, "as cargo in the worktree");
    git(&a, &["rm", "-rq", "crates/late"]);
    commit_all(&a, "gone");
    assert_eq!(crates(&w, &a, "gone in two steps"), "1");
    Ok(())
}

// A30.11
#[test]
fn directories_the_build_makes_stay() -> TestResult {
    let w = World::new("made-directories");
    let a = w.path("a");
    fs::create_dir_all(&a)?;
    git(&a, &["init", "-q"]);
    write(&a.join(".gitignore"), "target/\nCargo.lock\n*.gen.rs\n");
    write(&a.join("Cargo.toml"), "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n");
    // Runs once: nothing it lists changes. Makes an empty directory and one with an ignored file.
    let script = "fn main() {\n    println!(\"cargo:rerun-if-changed=build.rs\");\n    std::fs::create_dir_all(\"scratch/logs\").unwrap();\n    std::fs::create_dir_all(\"src/api\").unwrap();\n    std::fs::write(\"src/api/k.gen.rs\", \"pub const K: u8 = 1;\").unwrap();\n}\n";
    write(&a.join("build.rs"), script);
    write(&a.join("src/api/mod.rs"), "include!(\"k.gen.rs\");\n");
    write(
        &a.join("src/main.rs"),
        "mod api;\nfn main() { println!(\"{} {}\", api::K, std::path::Path::new(\"scratch/logs\").is_dir()); }\n",
    );
    commit_all(&a, "start");
    let run = |when: &str| {
        let r = agb(&w, &a, &["run"], &[]);
        assert_eq!((r.code(), r.stdout().trim()), (0, "1 true"), "{when}: {}", r.all());
    };
    run("first");
    run("again");
    // The directory's last tracked file moves out; what was generated beside it is still needed.
    fs::remove_file(a.join("src/api/mod.rs"))?;
    fs::remove_dir(a.join("src/api"))?;
    write(&a.join("src/api.rs"), "include!(\"api/k.gen.rs\");\n");
    run("only a generated file left there");
    run("and again");
    Ok(())
}

// A30.11
#[test]
fn what_a_command_generated_stays_in_a_directory_that_was_no_crate() -> TestResult {
    let w = World::new("made-by-command");
    let a = workspace(&w.path("a"));
    write(&a.join("crates/app/src/api/mod.rs"), "include!(\"k.gen.rs\");\n");
    write(&a.join("crates/app/src/main.rs"), "mod api;\nfn main() { println!(\"{}\", api::K); }\n");
    write(
        &a.join("crates/kit/src/main.rs"),
        "fn main() { std::fs::write(\"crates/app/src/api/k.gen.rs\", \"pub const K: u8 = 1;\").unwrap(); }\n",
    );
    commit_all(&a, "generated by a command");
    // Run once by hand: no build brings the file back.
    assert_eq!(agb(&w, &a, &["run", "-p", "kit"], &[]).code(), 0);
    let run = |when: &str| {
        let r = agb(&w, &a, &["run", "-p", "app"], &[]);
        assert_eq!((r.code(), r.stdout().trim()), (0, "1"), "{when}: {}", r.all());
    };
    run("generated");
    fs::remove_dir_all(a.join("crates/app/src/api"))?;
    write(&a.join("crates/app/src/api.rs"), "include!(\"api/k.gen.rs\");\n");
    run("only the generated file left there");
    run("and again");
    Ok(())
}

// A30.11
#[test]
fn a_kept_path_stays_when_its_crate_goes() -> TestResult {
    let w = World::new("kept-in-crate");
    let a = workspace(&w.path("a"));
    write(&a.join("Cargo.toml"), "[workspace]\nresolver = \"2\"\nmembers = [\"crates/app\"]\n");
    write(&a.join(".agents/agb/config.yaml"), "keep_generated:\n  - crates/kit/big.gen.rs\n");
    commit_all(&a, "kept");
    assert_eq!(agb(&w, &a, &["build"], &[]).code(), 0);
    let big = w.slot_src().join("crates/kit/big.gen.rs");
    write(&big, "slow to make\n");
    fs::remove_dir_all(a.join("crates/kit"))?;
    assert_eq!(agb(&w, &a, &["build"], &[]).code(), 0);
    assert_eq!(fs::read_to_string(&big)?, "slow to make\n");
    Ok(())
}

// A30.12
#[test]
fn a_slot_from_an_earlier_agb_is_rid_of_the_directories_it_left() -> TestResult {
    let w = World::new("left-before");
    let a = workspace(&w.path("a"));
    assert_eq!(crates(&w, &a, "both crates"), "2");
    let source = w.slot_src();
    fs::remove_file(source.join(".git/agb-layout"))?; // an earlier agb kept no record
    fs::create_dir_all(source.join("crates/empty/src"))?;
    write(&source.join("crates/generated/src/made.gen.rs"), "");
    assert_eq!(crates(&w, &a, "after the upgrade"), "2");
    // A directory no manifest takes for a crate may be one an Xcode script phase made once: it stays.
    let x = World::new("left-before-xcode");
    let r = repo(&x.path("app"));
    write(&r.join("rust/Cargo.toml"), "[workspace]\nmembers = [\"crates/*\"]\n");
    write(&r.join("rust/crates/kit/Cargo.toml"), "[package]\nname = \"kit\"\ninclude = [\"src/**/*.rs\"]\n");
    write(&r.join("rust/crates/kit/src/lib.rs"), "");
    commit_all(&r, "an app with a crate");
    assert_eq!(x.build(&r, &[]).code(), 0);
    let source = x.slot_src();
    fs::remove_file(source.join(".git/agb-layout"))?;
    fs::create_dir_all(source.join("Scratch"))?;
    fs::create_dir_all(source.join("rust/crates/left"))?;
    fs::create_dir_all(source.join("rust/crates/kit/src/gen"))?;
    assert_eq!(x.build(&r, &[]).code(), 0);
    assert!(source.join("rust/crates/kit/src/gen").is_dir(), "a crate's own directory");
    assert_eq!((source.join("Scratch").is_dir(), names(&source.join("rust/crates"))), (true, vec!["kit".to_string()]));
    Ok(())
}
