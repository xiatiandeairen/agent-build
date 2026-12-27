//! What the worktrees and the cargo workspaces of one repository share in the slot must not show in
//! a build: every program here prints what it was built from. Real cargo, no dependencies.
#![allow(clippy::expect_used)] // test helpers: a failed setup step should stop the test with its message
mod support;

use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::Command;
use support::cargo as agb;
use support::*;

fn manifest(dir: &Path, name: &str, more: &str) {
    write(&dir.join("Cargo.toml"), &format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n{more}"));
}

/// A repository with one commit of what `fill` puts in it, and a second worktree of that commit.
fn two_worktrees(w: &World, fill: impl Fn(&Path)) -> (PathBuf, PathBuf) {
    let (a, b) = (w.path("a"), w.path("b"));
    fs::create_dir_all(&a).expect("mkdir");
    git(&a, &["init", "-q"]);
    write(&a.join(".gitignore"), "target/\n");
    fill(&a);
    commit_all(&a, "start");
    git(&a, &["worktree", "add", "-q", "--detach", &b.to_string_lossy()]);
    (a, b)
}

/// Commits the workspace's lock file with it, as programs do: git-ignored, it would be cleared on every
/// switch and rerun the build scripts, which hides what these tests look for.
fn lock(workspace: &Path) {
    let r = Command::new("cargo").args(["generate-lockfile", "-q"]).current_dir(workspace).envs(toolchain_env()).status();
    assert!(r.expect("cargo").success(), "{}", workspace.display());
}

/// Runs `agb cargo run <args>` and returns what the program printed.
fn ran(w: &World, dir: &Path, args: &[&str]) -> String {
    let mut all = vec!["run"];
    all.extend_from_slice(args);
    let r = agb(w, dir, &all, &[]);
    assert_eq!(r.code(), 0, "{}: {}", dir.display(), r.all());
    r.stdout().trim().to_string()
}

fn rebuilds(w: &World, dir: &Path) -> bool {
    let r = agb(w, dir, &["build"], &[]);
    assert_eq!(r.code(), 0, "{}: {}", dir.display(), r.all());
    !r.stderr().contains(" rebuilt=0 ")
}

/// Points the link `at` to `to`, replacing what is there.
fn relink(to: &str, at: &Path) {
    let _ = fs::remove_file(at);
    symlink(to, at).expect("link");
}

// A22.1
#[test]
fn each_workspace_of_a_repository_gets_its_own_programs_and_stays_warm() -> TestResult {
    let w = World::new("two-workspaces");
    let (r, _) = two_worktrees(&w, |r| {
        for side in ["left", "right"] {
            let dir = r.join(side);
            manifest(&dir, "app", "[dependencies]\ncommon = { path = \"common\" }\n[workspace]\n");
            write(&dir.join("src/main.rs"), &format!("fn main() {{ println!(\"{side} {{}}\", common::WHO); }}\n"));
            manifest(&dir.join("common"), "common", "");
            let test = format!("#[test] fn who() {{ assert_eq!(WHO, \"left\"); }} // {side}\n");
            write(&dir.join("common/src/lib.rs"), &format!("pub const WHO: &str = \"{side}\";\n{test}"));
            lock(&dir);
        }
    });
    let (left, right) = (r.join("left"), r.join("right"));
    assert_eq!((ran(&w, &left, &[]).as_str(), ran(&w, &right, &[]).as_str()), ("left left", "right right"));
    assert_eq!(ran(&w, &r, &["--manifest-path", "left/Cargo.toml"]), "left left");
    assert_eq!(agb(&w, &left, &["test", "-p", "common"], &[]).code(), 0);
    let failed = agb(&w, &right, &["test", "-p", "common"], &[]);
    assert_eq!(failed.code(), 101, "right's own test fails: {}", failed.all());
    // Handed over from its own directory too, and neither undoes the other.
    assert!(!rebuilds(&w, &left) && !rebuilds(&w, &right.join("src")), "both were built already, from any directory inside");
    let handed = Command::new(r.join("left/../.agents/agb/output/target/debug/app")).output()?;
    assert_eq!(String::from_utf8_lossy(&handed.stdout).trim(), "right right");
    Ok(())
}

// A22.2
#[test]
fn the_target_directory_an_earlier_agb_left_is_removed_once() -> TestResult {
    let w = World::new("old-target");
    let (a, _) = two_worktrees(&w, |r| {
        manifest(r, "app", "");
        write(&r.join("src/main.rs"), "fn main() { println!(\"ok\"); }\n");
        lock(r);
    });
    assert_eq!(ran(&w, &a, &[]), "ok");
    let old = w.slot_src().with_file_name("target");
    write(&old.join("debug/app"), "built by an earlier agb");
    let r = agb(&w, &a, &["build"], &[]);
    assert_eq!(r.code(), 0, "{}", r.all());
    assert!(r.stderr().contains("agb: removed ") && !old.exists(), "{}", r.all());
    assert!(r.stderr().contains(" rebuilt=0 "), "what this agb built is still there: {}", r.all());
    let again = agb(&w, &a, &["build"], &[]);
    assert!(!again.stderr().contains("agb: removed "), "{}", again.all());
    Ok(())
}

/// `app`, whose program prints what `point` makes it read of `v1/` or `v2/`, and `other`, which reads
/// nothing of it.
fn app_and_other(r: &Path, main: &str, script: Option<&str>) {
    write(&r.join("Cargo.toml"), "[workspace]\nresolver = \"2\"\nmembers = [\"app\", \"other\"]\n");
    manifest(&r.join("app"), "app", "");
    for v in ["v1", "v2"] {
        write(&r.join(v).join("v.rs"), &format!("pub const V: &str = \"{v}\";\n"));
        write(&r.join(v).join("main.rs"), &format!("fn main() {{ println!(\"{v}\"); }}\n"));
    }
    for v in ["v1", "v2"] {
        write(&r.join(format!("app/{v}.rs")), &format!("pub const V: &str = \"{v}\";\n"));
    }
    if !main.is_empty() {
        write(&r.join("app/src/main.rs"), main);
    }
    if let Some(script) = script {
        write(&r.join("app/build.rs"), script);
    }
    manifest(&r.join("other"), "other", "");
    write(&r.join("other/src/lib.rs"), "");
}

const READS_CUR: &str = "include!(\"cur.rs\");\nfn main() { println!(\"{V}\"); }\n";
const READS_DIR: &str = "include!(\"dir/v.rs\");\nfn main() { println!(\"{V}\"); }\n";
const IF_V2: &str = "fn main() { println!(\"{}\", if env!(\"V\") == \"true\" { \"v2\" } else { \"v1\" }); }\n";
const SCRIPT_DIR: &str = "fn main() {\n    println!(\"cargo:rerun-if-changed=cur\");\n    println!(\"cargo:rustc-env=V={}\", std::fs::read_to_string(\"cur/v.rs\").unwrap().contains(\"v2\"));\n}\n";
const SCRIPT: &str = "fn main() {\n    println!(\"cargo:rerun-if-changed=cur\");\n    println!(\"cargo:rustc-env=V={}\", std::fs::read_to_string(\"cur\").unwrap().contains(\"v2\"));\n}\n";

// A22.3
#[test]
fn a_link_that_leads_elsewhere_in_another_worktree_is_built_anew() {
    let ways: [Way; 8] = [
        ("file-in-package", READS_CUR, None, |r, v| relink(&format!("../{v}.rs"), &r.join("app/src/cur.rs"))),
        ("file", READS_CUR, None, |r, v| relink(&format!("../../{v}/v.rs"), &r.join("app/src/cur.rs"))),
        ("directory", READS_DIR, None, |r, v| relink(&format!("../../{v}"), &r.join("app/src/dir"))),
        ("sources", "", None, |r, v| relink(&format!("../{v}"), &r.join("app/src"))),
        ("in-between", READS_CUR, None, |r, v| {
            relink("../../now/v.rs", &r.join("app/src/cur.rs"));
            relink(v, &r.join("now"));
        }),
        ("file-or-link", READS_CUR, None, |r, v| {
            relink("../../v1/v.rs", &r.join("app/src/cur.rs"));
            if v == "v2" {
                fs::remove_file(r.join("app/src/cur.rs")).expect("rm");
                fs::copy(r.join("v2/v.rs"), r.join("app/src/cur.rs")).expect("cp");
            }
        }),
        ("build-script", IF_V2, Some(SCRIPT), |r, v| relink(&format!("../{v}/v.rs"), &r.join("app/cur"))),
        ("build-script-directory", IF_V2, Some(SCRIPT_DIR), |r, v| relink(&format!("../{v}"), &r.join("app/cur"))),
    ];
    // Each in a world of its own, at the same time: one after another they take 20 seconds.
    std::thread::scope(|s| {
        for way in ways {
            s.spawn(move || relinked(way));
        }
    });
}

type Way = (&'static str, &'static str, Option<&'static str>, fn(&Path, &str));

fn relinked((name, main, script, point): Way) {
    let w = World::new(&format!("relinked-{name}"));
    let (a, b) = two_worktrees(&w, |r| {
        app_and_other(r, main, script);
        point(r, "v1");
        lock(r);
    });
    assert!(rebuilds(&w, &a));
    assert!(!rebuilds(&w, &b), "{name}: the same links");
    point(&b, "v2");
    assert_eq!(ran(&w, &b, &["-p", "app"]), "v2", "{name}: not committed");
    let r = agb(&w, &a, &["build"], &[]);
    assert!(r.stderr().contains("agb: rebuilt: app\n"), "{name}: only the package that reads it: {}", r.all());
    assert_eq!(ran(&w, &a, &["-p", "app"]), "v1", "{name}: back");
    commit_all(&b, "relinked");
    assert_eq!(ran(&w, &b, &["-p", "app"]), "v2", "{name}: committed");
    point(&b, "v1");
    assert_eq!(ran(&w, &b, &["-p", "app"]), "v1", "{name}: in one worktree");
    assert!(!rebuilds(&w, &b), "{name}: once");
}

// A22.3
#[test]
fn a_link_that_led_out_of_the_repository_is_built_anew_and_that_file_keeps_its_time() -> TestResult {
    let w = World::new("linked-outside");
    let outside = w.path("outside/v2.rs");
    write(&outside, "pub const V: &str = \"v2\";\n");
    let before = fs::metadata(&outside)?.modified()?;
    let (a, b) = two_worktrees(&w, |r| {
        app_and_other(r, READS_CUR, None);
        relink("../../v1/v.rs", &r.join("app/src/cur.rs"));
        lock(r);
    });
    relink(&outside.to_string_lossy(), &b.join("app/src/cur.rs"));
    for (dir, v) in [(&b, "v2"), (&a, "v1")] {
        assert_eq!(ran(&w, dir, &["-p", "app"]), v);
    }
    assert_eq!(fs::metadata(&outside)?.modified()?, before);
    Ok(())
}

// A22.3
#[test]
fn a_link_is_followed_past_a_worktree_that_does_not_have_it() -> TestResult {
    let w = World::new("link-away");
    let (a, b) = two_worktrees(&w, |r| {
        app_and_other(r, "", None);
        relink("../v1", &r.join("app/src"));
        lock(r);
    });
    let c = w.path("c");
    git(&a, &["worktree", "add", "-q", "--detach", &c.to_string_lossy()]);
    git(&c, &["rm", "-rq", "app"]);
    write(&c.join("Cargo.toml"), "[workspace]\nresolver = \"2\"\nmembers = [\"other\"]\n");
    lock(&c);
    commit_all(&c, "without app");
    relink("../v2", &b.join("app/src"));
    assert_eq!(ran(&w, &a, &["-p", "app"]), "v1");
    assert_eq!(agb(&w, &c, &["build"], &[]).code(), 0);
    assert_eq!(ran(&w, &b, &["-p", "app"]), "v2");
    Ok(())
}

// A22.3
#[test]
fn a_link_or_a_file_the_build_does_not_read_rebuilds_nothing() {
    // The repository's root is a package, so every file outside the other crate is one of its own.
    let w = World::new("unrelated-link");
    let (a, b) = two_worktrees(&w, |r| {
        write(&r.join("AGENTS.md"), "x\n");
        manifest(r, "root", "[workspace]\nmembers = [\"app\"]\n");
        write(&r.join("src/lib.rs"), "");
        manifest(&r.join("app"), "app", "[dependencies]\nroot = { path = \"..\" }\n");
        write(&r.join("app/src/main.rs"), "fn main() {}\n");
        lock(r);
    });
    symlink("AGENTS.md", b.join("CLAUDE.md")).expect("link");
    symlink("../src", b.join("app/root-src")).expect("link");
    write(&b.join("docs/new.md"), "x\n");
    let all = |dir: &Path| {
        let r = agb(&w, dir, &["build", "--workspace"], &[]);
        assert_eq!(r.code(), 0, "{}", r.all());
        r.stderr().contains(" rebuilt=0 ")
    };
    assert!(!all(&a));
    assert!(all(&b) && all(&a) && all(&b));
    // A link to a source the build reads: cargo cannot tell nobody reads it through the link. Once.
    symlink("src/lib.rs", b.join("ENTRY")).expect("link");
    all(&b);
    assert!(all(&a) && all(&b) && all(&a));
}
