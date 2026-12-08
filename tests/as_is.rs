//! Invocations that do not build in the slot run as is: the tool gets the caller's arguments,
//! directory, environment, stdin and exit status, and agb adds one line before handing over.
#![allow(clippy::expect_used)] // test helpers: a failed setup step should stop the test with its message
mod support;

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime};
use support::*;

/// Every file and directory under `dir` with its modification time.
fn stamps(dir: &Path) -> BTreeMap<PathBuf, SystemTime> {
    let mut out = BTreeMap::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        for p in fs::read_dir(&d).into_iter().flatten().flatten().map(|e| e.path()) {
            let Ok(meta) = fs::symlink_metadata(&p) else { continue };
            if meta.is_dir() {
                todo.push(p.clone());
            }
            out.insert(p, meta.modified().unwrap_or(SystemTime::UNIX_EPOCH));
        }
    }
    out
}

fn wait_for(path: &Path) {
    let start = Instant::now();
    while !path.exists() {
        assert!(start.elapsed() < Duration::from_secs(20), "timed out waiting for {}", path.display());
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Environment that makes the fake tool record what it was given.
fn recording(w: &World) -> Vec<(&'static str, String)> {
    let p = |s: &str| w.path(s).to_string_lossy().into_owned();
    vec![("FAKE_ARGS", p("seen-args")), ("FAKE_PWD", p("seen-pwd")), ("FAKE_ENV", p("seen-env"))]
}

fn seen(w: &World, what: &str) -> String {
    fs::read_to_string(w.path(&format!("seen-{what}"))).unwrap_or_default()
}

fn notice(command: &[&str]) -> String {
    format!("agb: not a slot build; running as is: {}", command.join(" "))
}

const XCODEBUILD_AS_IS: [&[&str]; 10] = [
    &["-list"],
    &["-version"],
    &["-showsdks"],
    &["-showBuildSettings", "-scheme", "App"],
    &["-showdestinations", "-scheme", "App"],
    &["-resolvePackageDependencies", "-scheme", "App"],
    &["-exportArchive", "-archivePath", "a.xcarchive", "-exportOptionsPlist", "o.plist", "-exportPath", "out"],
    &["-create-xcframework", "-library", "x.a", "-output", "X.xcframework"],
    &["build", "-target", "App", "-derivedDataPath", "dd"],
    &["clean", "-scheme", "App"],
];

// A31
#[test]
fn xcodebuild_invocations_that_do_not_build_run_as_is() {
    let w = World::new("asis-xcodebuild");
    let a = repo(&w.path("app"));
    let sub = a.join("App");
    for args in XCODEBUILD_AS_IS {
        let command = [&["xcodebuild"][..], args].concat();
        let env = [recording(&w), vec![("FAKE_EXIT", "70".to_string()), ("FAKE_ERROR", "x".to_string())]].concat();
        let r = w.run(&sub, &command, &env);
        assert_eq!(r.code(), 70, "{args:?}: {}", r.all());
        assert_eq!(seen(&w, "args").lines().collect::<Vec<_>>(), args, "the arguments were changed");
        let pwd = seen(&w, "pwd").trim_end().to_string();
        assert!(pwd.ends_with("/app/App"), "{args:?} ran in {pwd}");
        assert_eq!(r.stderr(), format!("{}\n{pwd}/x:1:1: error: boom\n", notice(&command)), "{args:?}");
        assert!(r.stdout().is_empty(), "{}", r.all());
    }
    assert!(!w.cache().join("slots").exists(), "a run that does not build made a slot");
}

// A31
#[test]
fn running_as_is_leaves_the_slot_and_the_output_alone_and_does_not_wait_for_the_slot() {
    let w = World::new("asis-slot");
    let a = repo(&w.path("app"));
    assert_eq!(w.build(&a, &[("FAKE_PRODUCT", "a".to_string())]).code(), 0);
    let slot = w.slot_src().parent().map(Path::to_path_buf).unwrap_or_default();
    let out = a.join(".agents/agent-build/output");
    let (slot_before, out_before) = (stamps(&slot), stamps(&out));
    assert!(out_before.keys().any(|p| p.ends_with("build.log")), "{out_before:?}");
    let r = w.run(&a, &["xcodebuild", "-showBuildSettings", "-scheme", "App"], &[]);
    assert_eq!(r.code(), 0, "{}", r.all());
    assert_eq!(stamps(&slot), slot_before, "running as is touched the slot");
    assert_eq!(stamps(&out), out_before, "running as is touched the last build's output");

    let started = w.path("started");
    let holder = w.spawn(&a, &[("FAKE_SLEEP", "3".to_string()), ("FAKE_STARTED", started.to_string_lossy().into_owned())]);
    wait_for(&started);
    let t = Instant::now();
    let r = w.run(&a, &["xcodebuild", "-list"], &[]);
    assert!(t.elapsed() < Duration::from_secs(2), "running as is waited for the slot");
    assert!(!r.stderr().contains("waiting for the slot"), "{}", r.all());
    let _ = holder.wait_with_output();
}

// A32
#[test]
fn cargo_invocations_that_do_not_build_run_as_is_in_the_worktree() {
    let w = World::new("asis-cargo");
    let a = repo(&w.path("app"));
    let fake = fixture("fake-xcodebuild").to_string_lossy().into_owned();
    let target = w.path("own-target").to_string_lossy().into_owned();
    for args in [
        &["fmt"][..],
        &["fmt", "--check"],
        &["add", "serde"],
        &["update"],
        &["clippy", "--fix"],
        &["metadata", "--format-version", "1"],
        &["install", "--path", "."],
        &["clean", "--target-dir", "t"],
        &["ndk", "build"],
        &["--version"],
    ] {
        let command = [&["cargo"][..], args].concat();
        let mut env = recording(&w);
        env.extend([
            ("AGENT_BUILD_CARGO", fake.clone()),
            ("RUSTC_WRAPPER", "sccache".to_string()),
            ("CARGO_TARGET_DIR", target.clone()),
            ("FAKE_EXIT", "3".to_string()),
        ]);
        let r = w.run(&a, &command, &env);
        assert_eq!(r.code(), 3, "{args:?}: {}", r.all());
        assert_eq!(r.stderr(), format!("{}\n", notice(&command)), "{args:?}");
        assert_eq!(seen(&w, "args").lines().collect::<Vec<_>>(), args, "the arguments were changed");
        assert!(seen(&w, "pwd").trim_end().ends_with("/app"), "{args:?} did not run in the worktree");
        let env_seen = seen(&w, "env");
        assert!(env_seen.contains("RUSTC_WRAPPER=sccache\n"), "{args:?}: the rustc wrapper was cleared");
        assert!(env_seen.contains(&format!("CARGO_TARGET_DIR={target}\n")), "{args:?}: the target directory was replaced");
    }
    let fmt = w.run(&a, &["cargo", "fmt"], &[("AGENT_BUILD_CARGO", fake), ("FAKE_TOUCH", "App/A.swift".to_string())]);
    assert_eq!(fmt.code(), 0, "{}", fmt.all());
    assert!(
        fs::read_to_string(a.join("App/A.swift")).unwrap_or_default().contains("changed by the build"),
        "fmt did not edit the worktree"
    );
    assert!(!w.cache().join("slots").exists(), "a run that does not build made a slot");
}

// A33
#[test]
fn running_as_is_is_the_tool_itself() {
    let w = World::new("asis-process");
    let a = repo(&w.path("app"));
    let (pid_file, stdin_file) = (w.path("pid"), w.path("stdin"));
    let env = [("FAKE_PID", pid_file.to_string_lossy().into_owned()), ("FAKE_STDIN", stdin_file.to_string_lossy().into_owned())];
    let mut child = w
        .command(&a, &env)
        .args(["xcodebuild", "-version"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn agb");
    let pid = child.id();
    child.stdin.take().expect("stdin").write_all(b"hello\n").expect("write stdin");
    let r = Run(child.wait_with_output().expect("wait for agb"));
    assert_eq!(r.code(), 0, "{}", r.all());
    assert_eq!(fs::read_to_string(&pid_file).unwrap_or_default().trim(), pid.to_string(), "the tool ran in another process");
    assert_eq!(fs::read_to_string(&stdin_file).unwrap_or_default(), "hello\n", "stdin did not reach the tool");

    let started = w.path("started");
    let env = [("FAKE_SLEEP", "5".to_string()), ("FAKE_STARTED", started.to_string_lossy().into_owned())];
    let child = w.command(&a, &env).args(["xcodebuild", "-list"]).stdout(Stdio::null()).stderr(Stdio::null()).spawn().expect("spawn");
    wait_for(&started);
    assert!(Command::new("kill").args(["-TERM", &child.id().to_string()]).status().expect("kill").success());
    let status = child.wait_with_output().expect("wait").status;
    assert_eq!(status.signal(), Some(15), "the tool's own end did not reach the caller: {status:?}");

    let missing =
        w.run(&a, &["xcodebuild", "-version"], &[("AGENT_BUILD_XCODEBUILD", w.path("nothing-here").to_string_lossy().into_owned())]);
    assert_eq!(missing.code(), 127, "{}", missing.all());
    assert!(missing.stderr().contains("agb: cannot run"), "{}", missing.all());

    let plain = w.path("plain");
    fs::create_dir_all(&plain).expect("mkdir");
    assert_eq!(w.run(&plain, &["xcodebuild", "-version"], &[]).code(), 0, "running as is needed a git repository");
    assert_eq!(w.run(&plain, &["xcodebuild", "build", "-scheme", "App"], &[]).code(), 64);
}

// A34
#[test]
fn xcodebuild_invocations_that_build_run_in_the_slot() {
    let w = World::new("asis-slot-builds");
    let a = repo(&w.path("app"));
    for args in [&["-workspace", "W.xcworkspace", "-scheme", "App"][..], &["clean", "build", "-scheme", "App"]] {
        let r = w.run(&a, &[&["xcodebuild"][..], args].concat(), &[]);
        assert_eq!(r.code(), 0, "{args:?}: {}", r.all());
        assert!(r.stderr().contains("agb: building in slot"), "{args:?}: {}", r.all());
        assert!(!r.stderr().contains("running as is"), "{args:?}: {}", r.all());
    }
}
