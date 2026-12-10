//! `agb cargo` through the real binary and the real cargo, on tests/fixtures/CargoSample: a
//! two-crate workspace with no dependencies (no network), a build script, a static library and a
//! program. Each build takes a second or two.
#![allow(clippy::expect_used)] // test helpers: a failed setup step should stop the test with its message
mod support;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, Instant};
use support::*;

/// Cargo and rustup find their toolchains under the real HOME, which the tests replace.
fn toolchain_env() -> Vec<(&'static str, String)> {
    let home = std::env::var("HOME").unwrap_or_default();
    let or = |k: &str, d: &str| std::env::var(k).unwrap_or_else(|_| format!("{home}/{d}"));
    vec![("CARGO_HOME", or("CARGO_HOME", ".cargo")), ("RUSTUP_HOME", or("RUSTUP_HOME", ".rustup")), ("CARGO_NET_OFFLINE", "true".into())]
}

fn with(extra: &[(&'static str, String)]) -> Vec<(&'static str, String)> {
    let mut v = toolchain_env();
    v.extend(extra.iter().cloned());
    v
}

/// A repository holding the sample workspace, committed.
fn sample(dir: &Path) -> PathBuf {
    fs::create_dir_all(dir.parent().expect("parent")).expect("mkdir");
    assert!(Command::new("cp").arg("-R").arg(fixture("CargoSample")).arg(dir).status().expect("cp").success());
    write(&dir.join(".gitignore"), "target/\n");
    git(dir, &["init", "-q"]);
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-qm", "sample"]);
    dir.to_path_buf()
}

fn agb(w: &World, cwd: &Path, args: &[&str], extra: &[(&'static str, String)]) -> Run {
    let mut full = vec!["cargo"];
    full.extend_from_slice(args);
    w.run(cwd, &full, &with(extra))
}

fn out(worktree: &Path, rel: &str) -> PathBuf {
    worktree.join(".agents/agent-build/output").join(rel)
}

fn set_version(repo: &Path, v: &str) {
    write(&repo.join("core/src/version.txt"), v);
    let lib = fs::read_to_string(repo.join("core/src/lib.rs")).expect("read lib");
    let lib = lib.replacen("\"v1\"", "include_str!(\"version.txt\")", 1);
    write(&repo.join("core/src/lib.rs"), &lib);
}

// A21
#[test]
fn builds_tests_and_runs_in_the_slot_and_reports_like_a_compiler() {
    let w = World::new("cargo-basic");
    let r = sample(&w.path("repo"));
    let first = agb(&w, &r, &["build"], &[]);
    assert_eq!(first.code(), 0, "{}", first.all());
    assert!(out(&r, "target/debug/libsample_ffi.a").is_file(), "{}", first.all());
    assert!(!r.join("target").exists(), "nothing is built in the worktree");
    let again = agb(&w, &r, &["build"], &[]);
    assert!(again.stderr().contains("units fresh=4 rebuilt=0"), "{}", again.all());
    let ran = agb(&w, &r, &["run", "-q", "--bin", "sample-tool"], &[]);
    assert_eq!((ran.code(), ran.stdout().trim()), (0, "sample-tool v1"), "{}", ran.all());
    let failed = agb(&w, &r, &["test"], &[("SAMPLE_FAIL", "1".into())]);
    assert_eq!(failed.code(), 101, "{}", failed.all());
    let at = format!("agb: test failed: tests::version_is_set: {}/core/src/lib.rs:11:9: SAMPLE_FAIL is set", r.display());
    assert!(failed.stderr().contains(&at), "{}", failed.all());
    fs::write(r.join("ffi/src/lib.rs"), "pub fn broken() -> u8 { \"x\" }\n").expect("write");
    let broken = agb(&w, &r, &["build"], &[]);
    assert_eq!(broken.code(), 101, "{}", broken.all());
    let error = format!("{}/ffi/src/lib.rs:1:25: error: mismatched types", r.display());
    assert!(broken.stderr().contains(&error), "{}", broken.all());
    assert!(fs::read_to_string(out(&r, "build.log")).expect("log").contains("expected `u8`"), "the log has rustc's full text");
}

// A22
#[test]
fn a_worktree_on_an_older_commit_never_gets_another_worktrees_build() {
    let w = World::new("cargo-older");
    let x = sample(&w.path("x"));
    let y = w.path("y");
    git(&x, &["worktree", "add", "-q", "--detach", &y.to_string_lossy()]);
    // y's files are older than any build of x, which is when Cargo, judging by modification time
    // alone, would take x's build for y's (measured with a shared build directory).
    assert!(Command::new("touch").args(["-t", "200001010000"]).arg(y.join("core/src/lib.rs")).status().expect("touch").success());
    set_version(&x, "v2");
    git(&x, &["add", "-A"]);
    git(&x, &["commit", "-qm", "v2"]);
    for (tree, want) in [(&x, "v2"), (&y, "v1"), (&x, "v2"), (&y, "v1")] {
        let ran = agb(&w, tree, &["run", "-q", "--bin", "sample-tool"], &[]);
        assert_eq!((ran.code(), ran.stdout().trim()), (0, format!("sample-tool {want}").as_str()), "{}", ran.all());
    }
}

fn rebuilt(r: &Run) -> String {
    r.stderr().lines().find_map(|l| l.strip_prefix("agb: rebuilt: ")).unwrap_or_default().to_string()
}

// A23
#[test]
fn another_worktree_reuses_the_slot_and_rebuilds_only_what_differs() {
    let w = World::new("cargo-reuse");
    let x = sample(&w.path("x"));
    let y = w.path("y");
    git(&x, &["worktree", "add", "-q", "--detach", &y.to_string_lossy()]);
    assert_eq!(agb(&w, &x, &["build"], &[]).code(), 0);
    let same = agb(&w, &y, &["build"], &[]);
    assert!(same.stderr().contains("rebuilt=0"), "same commit, nothing to build: {}", same.all());
    fs::write(y.join("ffi/src/bin/sample-tool.rs"), "fn main() { println!(\"changed\"); }\n").expect("write");
    let one = agb(&w, &y, &["build"], &[]);
    assert_eq!(rebuilt(&one), "sample-ffi", "only the changed crate: {}", one.all());
}

// A24
#[test]
fn rustc_runs_without_the_callers_wrapper() {
    let w = World::new("cargo-wrapper");
    let r = sample(&w.path("repo"));
    let wrapper = w.path("bad-wrapper");
    write(&wrapper, "#!/bin/sh\necho wrapper ran >&2\nexit 1\n");
    assert!(Command::new("chmod").arg("+x").arg(&wrapper).status().expect("chmod").success());
    let built = agb(&w, &r, &["build"], &[("RUSTC_WRAPPER", wrapper.to_string_lossy().into_owned())]);
    assert_eq!(built.code(), 0, "{}", built.all());
    assert!(built.stderr().contains("agb: RUSTC_WRAPPER cleared"), "{}", built.all());
}

// A25
#[test]
fn owns_the_target_directory_and_points_manifests_at_the_slot() {
    let w = World::new("cargo-args");
    let r = sample(&w.path("repo"));
    let elsewhere = w.path("elsewhere");
    let manifest = r.join("Cargo.toml").to_string_lossy().into_owned();
    let dir = elsewhere.to_string_lossy().into_owned();
    let built = agb(&w, &r, &["build", "--target-dir", &dir, "--manifest-path", &manifest], &[("CARGO_TARGET_DIR", dir.clone())]);
    assert_eq!(built.code(), 0, "{}", built.all());
    assert!(built.stderr().contains(&format!("agb: ignored --target-dir {dir}")), "{}", built.all());
    assert!(built.stderr().contains("--manifest-path") && built.stderr().contains("building the slot's copy"), "{}", built.all());
    assert!(!elsewhere.exists(), "neither the flag nor the environment moved the target directory");
}

// A32
#[test]
fn clean_runs_as_is_and_leaves_the_slot_warm() {
    let w = World::new("cargo-clean");
    let r = sample(&w.path("repo"));
    assert_eq!(agb(&w, &r, &["build"], &[]).code(), 0);
    let target = w.slot_src().with_file_name("target");
    let cleaned = agb(&w, &r, &["clean"], &[]);
    assert_eq!(cleaned.code(), 0, "{}", cleaned.all());
    assert!(cleaned.stderr().starts_with("agb: not a slot build; running as is: cargo clean\n"), "{}", cleaned.all());
    assert!(target.join("debug").is_dir(), "clean emptied the slot every worktree shares");
    let again = agb(&w, &r, &["build"], &[]);
    assert!(again.stderr().contains(" rebuilt=0 "), "the build after clean was not warm: {}", again.all());
}

// A26
#[test]
fn hands_back_only_this_builds_products_and_keeps_them_through_checks() {
    let w = World::new("cargo-products");
    let r = sample(&w.path("repo"));
    assert_eq!(agb(&w, &r, &["build"], &[]).code(), 0);
    let mut found: Vec<String> = Vec::new();
    let mut todo = vec![out(&r, "target")];
    while let Some(d) = todo.pop() {
        for p in fs::read_dir(&d).expect("read").map(|e| e.expect("entry").path()) {
            if p.is_dir() {
                todo.push(p)
            } else {
                found.push(p.strip_prefix(out(&r, "target")).expect("under").to_string_lossy().into_owned())
            }
        }
    }
    found.sort();
    assert_eq!(found, ["debug/libsample_ffi.a", "debug/sample-tool"]);
    assert_eq!(agb(&w, &r, &["check"], &[]).code(), 0);
    assert_eq!(agb(&w, &r, &["test"], &[]).code(), 0);
    assert!(out(&r, "target/debug/libsample_ffi.a").is_file(), "check and test leave the products alone");
    fs::write(r.join("ffi/src/lib.rs"), "pub fn broken() -> u8 { \"x\" }\n").expect("write");
    let broken = agb(&w, &r, &["build"], &[]);
    assert_eq!(broken.code(), 101);
    assert!(!out(&r, "target").exists() && !broken.stderr().contains("products="), "a failed build hands back nothing old");
}

fn wait_for(path: &Path) {
    let start = Instant::now();
    while !path.exists() {
        assert!(start.elapsed() < Duration::from_secs(20), "timed out waiting for {}", path.display());
        std::thread::sleep(Duration::from_millis(50));
    }
}

// A27
#[test]
fn xcodebuild_and_cargo_share_one_slot_and_keep_their_own_outputs() {
    let w = World::new("cargo-mixed");
    let r = sample(&w.path("repo"));
    let fake = vec![
        ("FAKE_SLEEP", "2".to_string()),
        ("FAKE_STARTED", w.path("x-started").to_string_lossy().into_owned()),
        ("FAKE_PRODUCT", "app".into()),
    ];
    let xcode: Child =
        w.command(&r, &fake).args(["xcodebuild", "build", "-scheme", "App"]).stderr(std::process::Stdio::piped()).spawn().expect("spawn");
    wait_for(&w.path("x-started"));
    let pid = xcode.id();
    let cargo = agb(&w, &r, &["build"], &[]);
    let xcode = Run(xcode.wait_with_output().expect("wait"));
    assert_eq!((xcode.code(), cargo.code()), (0, 0), "{}\n{}", xcode.all(), cargo.all());
    assert!(cargo.stderr().contains(&format!("waiting for the slot: pid {pid}")), "{}", cargo.all());
    assert!(out(&r, "Products/Debug/App.app/App").is_file() && out(&r, "target/debug/libsample_ffi.a").is_file());
}

/// A program whose build scripts write git-ignored files into the source tree, as swift-bridge
/// and cbindgen setups do, against cargo's advice to write only into OUT_DIR. The root's script
/// writes `gen/app.txt` only when it is missing and lists just itself and `marker.txt` in
/// `rerun-if-changed`; the library in the submodule `sub` writes `gen/sub.txt` every time and
/// prints no `rerun-if` at all (cargo then watches the package's files, ignored ones excluded).
fn generating(w: &World) -> PathBuf {
    let sub = w.path("subrepo");
    fs::create_dir_all(&sub).expect("mkdir");
    git(&sub, &["init", "-q"]);
    write(&sub.join(".gitignore"), "gen/\n");
    write(&sub.join("lib/Cargo.toml"), "[package]\nname = \"sublib\"\nversion = \"0.1.0\"\nedition = \"2021\"\n");
    write(
        &sub.join("lib/build.rs"),
        "fn main() {\n    std::fs::create_dir_all(\"gen\").unwrap();\n    std::fs::write(\"gen/sub.txt\", \"sub\").unwrap();\n}\n",
    );
    write(&sub.join("lib/src/lib.rs"), "pub fn sub() -> &'static str {\n    include_str!(\"../gen/sub.txt\")\n}\n");
    commit_all(&sub, "library");
    let app = w.path("app");
    fs::create_dir_all(&app).expect("mkdir");
    git(&app, &["init", "-q"]);
    write(&app.join(".gitignore"), "gen/\ntarget/\n");
    write(&app.join("marker.txt"), "A\n");
    write(
        &app.join("Cargo.toml"),
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\nsublib = { path = \"sub/lib\" }\n",
    );
    write(
        &app.join("build.rs"),
        "use std::{fs, path::Path};\nfn main() {\n    if !Path::new(\"gen/app.txt\").exists() {\n        fs::create_dir_all(\"gen\").unwrap();\n        fs::write(\"gen/app.txt\", fs::read_to_string(\"marker.txt\").unwrap()).unwrap();\n    }\n    println!(\"cargo:rerun-if-changed=build.rs\");\n    println!(\"cargo:rerun-if-changed=marker.txt\");\n}\n",
    );
    write(&app.join("src/main.rs"), "fn main() {\n    println!(\"{} {}\", include_str!(\"../gen/app.txt\").trim(), sublib::sub());\n}\n");
    git(&app, &["submodule", "add", "-q", &sub.to_string_lossy(), "sub"]);
    let lock = Command::new("cargo").arg("generate-lockfile").current_dir(&app).envs(toolchain_env()).status().expect("cargo");
    assert!(lock.success(), "cargo generate-lockfile");
    commit_all(&app, "app");
    app
}

// A30.4
#[test]
fn build_scripts_run_again_when_a_switch_cleared_what_they_generated() {
    let w = World::new("cargo-switch-gen");
    let a = generating(&w);
    let b = w.path("b");
    git(&a, &["worktree", "add", "-q", "--detach", &b.to_string_lossy()]);
    git(&b, &["submodule", "update", "-q", "--init"]);
    let run = |tree: &Path| agb(&w, tree, &["run", "-q"], &[]);
    let first = run(&a);
    assert_eq!((first.code(), first.stdout().trim()), (0, "A sub"), "{}", first.all());

    // b is at the same commit: nothing it builds from changed, only the generated files were cleared.
    let switched = run(&b);
    assert_eq!((switched.code(), switched.stdout().trim()), (0, "A sub"), "{}", switched.all());
    let again = agb(&w, &b, &["build"], &[]);
    assert!(again.stderr().contains(" rebuilt=0 "), "the same worktree again is warm: {}", again.all());

    // Back to a, whose marker changed meanwhile: generated from a's files, not left over from b.
    write(&a.join("marker.txt"), "C\n");
    let back = run(&a);
    assert_eq!((back.code(), back.stdout().trim()), (0, "C sub"), "{}", back.all());
}

// A30.5
#[test]
fn a_switch_that_clears_nothing_reruns_no_build_script() {
    let w = World::new("cargo-switch-outdir");
    let x = sample(&w.path("x"));
    let y = w.path("y");
    git(&x, &["worktree", "add", "-q", "--detach", &y.to_string_lossy()]);
    assert_eq!(agb(&w, &x, &["build"], &[]).code(), 0);
    let script = w.slot_src().join("core/build.rs");
    let before = fs::metadata(&script).and_then(|m| m.modified()).expect("mtime");
    for tree in [&y, &x] {
        let r = agb(&w, tree, &["build"], &[]);
        assert!(r.stderr().contains(" rebuilt=0 "), "the build script writes only OUT_DIR, nothing to redo: {}", r.all());
    }
    assert_eq!(fs::metadata(&script).and_then(|m| m.modified()).expect("mtime"), before, "the build script was touched");
}

/// A program linking a static library its build script finds in the git-ignored `gen/lib`.
fn linking_ignored(w: &World) -> PathBuf {
    let app = w.path("app");
    fs::create_dir_all(app.join("gen/lib")).expect("mkdir");
    git(&app, &["init", "-q"]);
    write(&app.join(".gitignore"), "gen/\ntarget/\n");
    write(&app.join("Cargo.toml"), "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n");
    write(
        &app.join("build.rs"),
        "fn main() {\n    let dir = std::env::var(\"CARGO_MANIFEST_DIR\").unwrap();\n    println!(\"cargo:rustc-link-search=native={dir}/gen/lib\");\n    println!(\"cargo:rustc-link-lib=static=foo\");\n}\n",
    );
    write(&app.join("src/main.rs"), "extern \"C\" {\n    fn foo() -> i32;\n}\nfn main() {\n    println!(\"{}\", unsafe { foo() });\n}\n");
    write(&app.join("foo.c"), "int foo(void) { return 7; }\n");
    let obj = app.join("gen/foo.o");
    assert!(Command::new("cc").arg("-c").arg(app.join("foo.c")).arg("-o").arg(&obj).status().expect("cc").success());
    assert!(Command::new("ar").arg("rcs").arg(app.join("gen/lib/libfoo.a")).arg(&obj).status().expect("ar").success());
    let lock = Command::new("cargo").arg("generate-lockfile").current_dir(&app).envs(toolchain_env()).status().expect("cargo");
    assert!(lock.success(), "cargo generate-lockfile");
    commit_all(&app, "app");
    app
}

const P8: &str = "agb: the build needs files that are in the worktree but not in the slot";

/// The paths the P8 message lists to append under `ignored_inputs`, sorted.
fn named(stderr: &str) -> Vec<String> {
    let Some(at) = stderr.find(P8) else { return Vec::new() };
    let mut v: Vec<String> = stderr[at..].lines().skip(2).map_while(|l| l.strip_prefix("  - ")).map(str::to_string).collect();
    v.sort();
    v
}

// A11.5
#[test]
fn a_library_directory_only_the_linkers_note_names_is_named() {
    // rustc's error says only "linking with `cc` failed"; the path is in its note:
    // "ld: warning: search path '…/gen/lib' not found".
    let w = World::new("cargo-ignored-link");
    let a = linking_ignored(&w);
    let r = agb(&w, &a, &["build"], &[]);
    assert_ne!(r.code(), 0, "{}", r.all());
    assert!(r.stderr().contains("run again:\nignored_inputs:\n  - gen\n"), "{}", r.all());

    write(&a.join(".agents/agent-build/config.yaml"), "ignored_inputs:\n  - gen\n");
    let r = agb(&w, &a, &["run", "-q"], &[]);
    assert_eq!((r.code(), r.stdout().trim()), (0, "7"), "{}", r.all());
}

// A11.6
#[test]
fn files_rustc_could_not_read_are_named_all_at_once() {
    let w = World::new("cargo-ignored");
    // The workspace in a subdirectory: rustc quotes paths relative to it, not to the repository.
    let repo = w.path("repo");
    let r = repo.join("rust");
    fs::create_dir_all(&repo).expect("mkdir");
    assert!(Command::new("cp").arg("-R").arg(fixture("CargoSample")).arg(&r).status().expect("cp").success());
    write(&repo.join(".gitignore"), "target/\nrust/core/data*/\nrust/core/abs/\n");
    git(&repo, &["init", "-q"]);
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-qm", "sample"]);
    let lib = fs::read_to_string(r.join("core/src/lib.rs")).expect("read lib");

    // A plain compile error quoting a name names nothing.
    write(&r.join("core/src/lib.rs"), &format!("{lib}pub fn f() -> u8 {{ foo }}\n"));
    let plain = agb(&w, &r, &["build"], &[]);
    assert_eq!(plain.code(), 101, "{}", plain.all());
    assert!(plain.stderr().contains("cannot find value `foo`") && !plain.stderr().contains(P8), "{}", plain.all());

    // Seven ignored files read relative to a member's source and one read by absolute path.
    let mut dirs: Vec<String> = (1..=7).map(|i| format!("rust/core/data{i}")).collect();
    let mut reads: Vec<String> = (1..=7).map(|i| format!("include_str!(\"../data{i}/gen.txt\")")).collect();
    reads.push("include_str!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/abs/gen.txt\"))".into());
    dirs.push("rust/core/abs".into());
    dirs.iter().for_each(|d| write(&repo.join(d).join("gen.txt"), "x"));
    write(&r.join("core/src/lib.rs"), &format!("{lib}pub const DATA: [&str; 8] = [{}];\n", reads.join(", ")));
    let first = agb(&w, &r, &["build"], &[]);
    assert_eq!(first.code(), 101, "{}", first.all());
    dirs.sort();
    assert_eq!(named(&first.stderr()), dirs, "{}", first.all());

    let declared: String = dirs.iter().map(|d| format!("  - {d}\n")).collect();
    write(&repo.join(".agents/agent-build/config.yaml"), &format!("ignored_inputs:\n{declared}"));
    let second = agb(&w, &r, &["build"], &[]);
    assert_eq!(second.code(), 0, "declared once, it builds: {}", second.all());
}
