//! `agb cargo` naming the git-ignored files a failed build needed (P8), through the real binary and
//! the real cargo: a linker's note, rustc's quoted paths, a build script's relative words.
#![allow(clippy::expect_used)] // test helpers: a failed setup step should stop the test with its message
mod support;

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use support::cargo as agb;
use support::*;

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

// A11.5
#[test]
fn a_path_only_a_warning_quotes_is_not_named_for_an_error() {
    // A member compiles with a warning whose source line quotes an ignored file the worktree has;
    // the other member fails on a name of its own. Only the error was said of the failure.
    let w = World::new("cargo-ignored-warn");
    let app = w.path("ws");
    fs::create_dir_all(app.join("gen")).expect("mkdir");
    git(&app, &["init", "-q"]);
    write(&app.join(".gitignore"), "gen/\ntarget/\n");
    write(&app.join("gen/old.txt"), "stale\n");
    write(&app.join("Cargo.toml"), "[workspace]\nmembers = [\"w\", \"app\"]\nresolver = \"2\"\n");
    write(&app.join("w/Cargo.toml"), "[package]\nname = \"w\"\nversion = \"0.1.0\"\nedition = \"2021\"\n");
    write(&app.join("w/src/lib.rs"), "pub fn f() {\n    let unused = \"gen/old.txt\";\n}\n");
    let manifest = "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[dependencies]\nw = { path = \"../w\" }\n";
    write(&app.join("app/Cargo.toml"), manifest);
    write(&app.join("app/src/main.rs"), "fn main() {\n    w::f();\n    foo\n}\n");
    let lock = Command::new("cargo").arg("generate-lockfile").current_dir(&app).envs(toolchain_env()).status().expect("cargo");
    assert!(lock.success(), "cargo generate-lockfile");
    commit_all(&app, "ws");
    let r = agb(&w, &app, &["build"], &[]);
    assert_eq!(r.code(), 101, "{}", r.all());
    assert!(r.stderr().contains("warnings=1") && r.stderr().contains("cannot find value `foo`"), "{}", r.all());
    assert!(!r.stderr().contains(P8), "{}", r.all());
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
    // The same next step is on the summary line, the one line `tail -1` keeps.
    let last = first.stderr().lines().last().unwrap_or_default().to_string();
    assert!(last.starts_with("agb: failed ") && last.contains(" next: list 8 git-ignored paths under ignored_inputs"), "{last}");
    assert!(dirs.iter().all(|d| last.contains(d.as_str())), "{last}");
    assert!(!plain.stderr().contains(" next: "), "a plain compile error has no next step: {}", plain.all());

    let declared: String = dirs.iter().map(|d| format!("  - {d}\n")).collect();
    write(&repo.join(".agents/agent-build/config.yaml"), &format!("ignored_inputs:\n{declared}"));
    let second = agb(&w, &r, &["build"], &[]);
    assert_eq!(second.code(), 0, "declared once, it builds: {}", second.all());
}

// A11.7
#[test]
fn a_build_scripts_relative_path_names_only_its_own_package() {
    let w = World::new("cargo-script-relative");
    let repo = w.path("repo");
    let r = repo.join("rust");
    let member = |name: &str, build: Option<&str>| {
        write(&r.join(name).join("Cargo.toml"), &format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n"));
        write(&r.join(name).join("src/lib.rs"), "pub fn f() -> u8 { 1 }\n");
        if let Some(b) = build {
            write(&r.join(name).join("build.rs"), b);
        }
    };
    write(&r.join("Cargo.toml"), "[workspace]\nmembers = [\"bs\", \"d1\", \"dot\"]\nresolver = \"2\"\n");
    // A build script runs in its package's directory and words what it misses relative to it.
    member("bs", Some("fn main() { std::fs::read(\"assets/data.bin\").expect(\"assets/data.bin missing: run ./gen.sh first\"); }\n"));
    member("d1", None);
    member(
        "dot",
        Some(
            "fn main() {\n    let (a, b) = (\"./assets/x.bin\", \"../shared/y.bin\");\n    \
             if !std::path::Path::new(a).exists() || !std::path::Path::new(b).exists() { panic!(\"{a} missing; {b} missing\") }\n}\n",
        ),
    );
    write(&repo.join(".gitignore"), "target/\nassets/\nshared/\n");
    git(&repo, &["init", "-q"]);
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-qm", "three members"]);
    // Every member has its generated assets in the worktree, as a generator run over all of them leaves them.
    for f in ["bs/assets/data.bin", "d1/assets/data.bin", "dot/assets/x.bin", "shared/y.bin"] {
        write(&r.join(f), "x");
    }

    let bs = agb(&w, &r, &["build", "-p", "bs"], &[]);
    assert_eq!(bs.code(), 101, "{}", bs.all());
    assert_eq!(named(&bs.stderr()), ["rust/bs/assets"], "d1 has the same path but did not fail: {}", bs.all());
    let dot = agb(&w, &r, &["build", "-p", "dot"], &[]);
    assert_eq!(dot.code(), 101, "{}", dot.all());
    assert_eq!(named(&dot.stderr()), ["rust/dot/assets", "rust/shared"], "./ and ../ are relative too: {}", dot.all());

    write(&repo.join(".agents/agent-build/config.yaml"), "ignored_inputs:\n  - rust/bs/assets\n  - rust/dot/assets\n  - rust/shared\n");
    let declared = agb(&w, &r, &["build", "-p", "bs", "-p", "dot"], &[]);
    assert_eq!(declared.code(), 0, "declared, it builds: {}", declared.all());
}

// A1.10
#[test]
fn a_manifest_path_into_an_ignored_directory_is_refused_before_the_slot_naming_that_directory() {
    let w = World::new("cargo-ignored-manifest");
    let r = repo(&w.path("repo"));
    write(&r.join(".gitignore"), "tasks/\n/.work/\n");
    commit_all(&r, "ignore");
    for dir in ["tasks/ign", ".work/tasks/x/ign"] {
        write(&r.join(dir).join("Cargo.toml"), "[package]\nname = \"ign\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n");
        write(&r.join(dir).join("src/main.rs"), "fn main() {}\n");
        let manifest = format!("{dir}/Cargo.toml");
        let run = agb(&w, &r, &["build", "--manifest-path", &manifest], &[]);
        assert_eq!(run.code(), 64, "{}", run.all());
        assert!(
            run.stderr().contains(&format!("ignored_inputs:\n  - {dir}\n")) || run.stderr().ends_with(&format!("  - {dir}")),
            "{}",
            run.all()
        );
        assert!(!w.cache().join("slots").exists(), "refused before any slot: {}", run.all());
        assert!(!r.join(".agents/agent-build/output").exists(), "nothing written to the worktree");
    }
    // Declared, the same command builds in the slot.
    write(&r.join(".agents/agent-build/config.yaml"), "ignored_inputs:\n  - tasks/ign\n");
    let ok = agb(&w, &r, &["build", "--manifest-path", "tasks/ign/Cargo.toml"], &[]);
    assert_eq!(ok.code(), 0, "{}", ok.all());
}
