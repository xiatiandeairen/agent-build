//! Rerunning build scripts for the packages the slot really holds: a crate deleted, moved or added
//! but not committed, and a `Cargo.toml` no package can come from.
#![allow(clippy::expect_used)] // test helpers: a failed setup step should stop the test with its message
mod support;

use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, SystemTime};
use support::cargo as agb;
use support::*;

fn package(dir: &Path, name: &str) {
    write(&dir.join("Cargo.toml"), &format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n"));
    write(&dir.join("build.rs"), "fn main() {}\n");
}

// A30.8
#[test]
fn a_manifest_missing_from_disk_or_unreadable_does_not_stop_the_sync() -> TestResult {
    type Change = fn(&Path);
    let changes: [(&str, Change); 6] = [
        ("deleted", |a| fs::remove_dir_all(a.join("kit")).expect("rm")),
        ("moved", |a| fs::rename(a.join("kit"), a.join("moved")).expect("mv")),
        ("moved-staged", |a| drop(git(a, &["mv", "kit", "moved"]))),
        ("deleted-in-submodule", |a| fs::remove_dir_all(a.join("sub/kit")).expect("rm")),
        // Committed: test data of a tool that reads manifests. The build never uses it.
        ("not-utf8", |a| {
            fs::write(a.join("kit/Cargo.toml"), b"[package]\nname = \"\xff\xfe\"\n").expect("write");
            commit_all(a, "test data");
        }),
        ("dangling-link", |a| {
            fs::remove_file(a.join("kit/Cargo.toml")).expect("rm");
            symlink("nowhere", a.join("kit/Cargo.toml")).expect("link");
            commit_all(a, "test data");
        }),
    ];
    let w = World::new("manifests");
    let lib = repo(&w.path("lib"));
    package(&lib.join("kit"), "libkit");
    commit_all(&lib, "a crate");
    let old = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    for (name, change) in changes {
        let a = repo(&w.path(name));
        package(&a.join("kit"), "kit");
        package(&a.join("other"), "other");
        git(&a, &["submodule", "add", "-q", &lib.to_string_lossy(), "sub"]);
        commit_all(&a, "crates");
        let b = w.path(&format!("{name}-b"));
        git(&a, &["worktree", "add", "-q", "--detach", &b.to_string_lossy()]);
        change(&a);
        let slots = w.cache().join("slots");
        let built = |wt: &Path, when: &str| {
            let r = w.build(wt, &[]);
            assert_eq!(r.code(), 0, "{name}, {when}: {}", r.all());
            let slot = names(&slots).into_iter().find(|n| n.starts_with(&format!("{name}-"))).unwrap_or_default();
            let source = slots.join(slot).join("source");
            assert_eq!(snapshot(&source), snapshot(wt), "{name}, {when}");
            source
        };
        let source = built(&a, "a new slot");
        built(&b, "another worktree");
        let script = source.join("other/build.rs");
        fs::File::options().write(true).open(&script)?.set_modified(old)?;
        write(&source.join("Left.generated"), "cleared on the switch, so build scripts rerun\n");
        built(&a, "back from another worktree");
        assert!(fs::metadata(&script)?.modified()? > old, "{name}: the other packages' scripts still rerun");
    }
    Ok(())
}

// A30.9
#[test]
fn a_crate_not_committed_yet_generates_its_files_again_after_a_switch() -> TestResult {
    let w = World::new("new-crate");
    let a = w.path("app");
    fs::create_dir_all(&a)?;
    git(&a, &["init", "-q"]);
    write(&a.join(".gitignore"), "generated.rs\ntarget/\n");
    write(&a.join("Cargo.toml"), "[workspace]\nresolver = \"2\"\nmembers = [\"crates/*\"]\n");
    commit_all(&a, "a workspace");
    let b = w.path("b");
    git(&a, &["worktree", "add", "-q", "--detach", &b.to_string_lossy()]);
    for wt in [&a, &b] {
        package(&wt.join("crates/kit"), "kit");
        // As a code generator does: it writes into the source tree, and says when it needs to run again.
        let script = "fn main() {\n    println!(\"cargo:rerun-if-changed=build.rs\");\n    std::fs::write(\"src/generated.rs\", \"pub const N: u8 = 1;\").unwrap();\n}\n";
        write(&wt.join("crates/kit/build.rs"), script);
        write(&wt.join("crates/kit/src/lib.rs"), "pub mod generated;\n");
        assert!(Command::new("cargo").arg("generate-lockfile").current_dir(wt).envs(toolchain_env()).status()?.success());
    }
    for (when, wt) in [("a new slot", &a), ("a to b", &b), ("b to a", &a)] {
        let r = agb(&w, wt, &["build"], &[]);
        assert_eq!(r.code(), 0, "{when}: {}", r.all());
    }
    Ok(())
}
