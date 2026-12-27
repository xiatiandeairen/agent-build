//! `agb slots` lists what agb keeps on disk and removes slots no build is using.
#![allow(clippy::expect_used)] // test helpers: a failed setup step should stop the test with its message
mod support;

use agent_build_core::json::{self, Json};
use agent_build_core::slots::{age, size};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};
use support::*;

fn fake(w: &World, name: &str, sleep: &str) -> Vec<(&'static str, String)> {
    let p = |s: &str| w.path(&format!("{name}-{s}")).to_string_lossy().into_owned();
    vec![("FAKE_SLEEP", sleep.to_string()), ("FAKE_STARTED", p("started")), ("FAKE_DONE", p("done"))]
}

fn wait_for(path: &Path) {
    let start = Instant::now();
    while !path.exists() {
        assert!(start.elapsed() < Duration::from_secs(20), "timed out waiting for {}", path.display());
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn slot_of(w: &World, prefix: &str) -> PathBuf {
    fs::read_dir(w.cache().join("slots"))
        .expect("slots dir")
        .map(|e| e.expect("entry").path())
        .find(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with(prefix)))
        .expect("the project's slot")
}

// A37
#[test]
fn lists_every_slot_with_its_last_worktree_and_marks_the_ones_whose_worktree_is_gone() {
    let w = World::new("slots-list");
    let (one, two) = (repo(&w.path("one")), repo(&w.path("two")));
    assert_eq!(w.build(&one, &[]).code(), 0);
    assert_eq!(w.build(&two, &[]).code(), 0);
    fs::remove_dir_all(&two).expect("delete the second worktree");
    let r = w.run(&w.path(""), &["slots"], &[]);
    assert_eq!(r.code(), 0, "{}", r.all());
    let out = r.stdout();
    assert!(out.contains(&format!("{}\n", one.display())), "{out}");
    assert!(out.contains(&format!("{} (gone)", two.display())), "{out}");
    assert!(out.lines().last().is_some_and(|l| l.contains("in 2 slots") && l.contains("agb slots remove")), "{out}");
    assert!(
        !w.cache().join("slots").read_dir().expect("slots").any(|e| e.expect("e").path().join("lock").exists()),
        "locks live in the state directory"
    );
}

// A37
#[test]
fn removes_a_slot_only_when_no_build_holds_it() {
    let w = World::new("slots-remove");
    let a = repo(&w.path("one"));
    let busy = w.spawn(&a, &fake(&w, "a", "3"));
    wait_for(&w.path("a-started"));
    let slot = slot_of(&w, "one-");
    let name = slot.file_name().expect("name").to_string_lossy().into_owned();
    let refused = w.run(&a, &["slots", "remove", &name], &[]);
    assert_eq!(refused.code(), 1, "{}", refused.all());
    assert!(refused.stderr().contains("is in use (pid") && slot.join("source").exists(), "{}", refused.all());
    assert_eq!(Run(busy.wait_with_output().expect("wait")).code(), 0);
    let removed = w.run(&a, &["slots", "remove", &name], &[]);
    assert_eq!(removed.code(), 0, "{}", removed.all());
    assert!(removed.stdout().contains(&format!("removed `{name}`")) && !slot.exists(), "{}", removed.all());
    assert_eq!(w.build(&a, &[]).code(), 0, "the project builds again from a new slot");
}

// A37.2
#[test]
fn refuses_names_that_are_not_slots() {
    let w = World::new("slots-names");
    let a = repo(&w.path("one"));
    assert_eq!(w.build(&a, &[]).code(), 0);
    for bad in ["nope-12345678", "..", "../xdg-cache"] {
        let r = w.run(&a, &["slots", "remove", bad], &[]);
        assert_eq!(r.code(), 1, "{bad}: {}", r.all());
        assert!(r.stderr().contains("no slot named"), "{}", r.all());
    }
    assert!(w.cache().join("slots").exists());
    assert_eq!(w.run(&a, &["slots", "remove"], &[]).code(), 64, "a remove with no names is a usage error");
}

/// A slot directory of `kib` KiB and, when given, the record of the build that last used it.
fn fake_slot(w: &World, name: &str, kib: usize, last: Option<(&Path, u64)>) {
    write(&w.cache().join("slots").join(name).join("blob"), &"x".repeat(kib * 1024));
    if let Some((worktree, idle_secs)) = last {
        let owner = w.path("xdg-state/agent-build/slots").join(name).join("owner");
        write(&owner, &format!("pid 1, worktree {}\n", worktree.display()));
        let file = fs::File::options().write(true).open(&owner).expect("open owner");
        file.set_modified(SystemTime::now() - Duration::from_secs(idle_secs)).expect("set mtime");
    }
}

/// The table row `agb slots` prints for what one JSON line says.
fn row(slot: &Json) -> String {
    let idle = slot.get("idle_s").num().map_or("?".to_string(), |s| age(s as u64));
    let worktree = match (slot.get("worktree").str(), slot.get("worktree_exists")) {
        (Some(w), Json::Bool(true)) => w.to_string(),
        (Some(w), Json::Bool(false)) => format!("{w} (gone)"),
        _ => "?".to_string(),
    };
    let bytes = slot.get("bytes").num().expect("bytes") as u64;
    format!("{:>7}  {:>4}  {}  {}", size(bytes), idle, slot.get("name").str().expect("name"), worktree)
}

// A39
#[test]
fn json_lists_the_same_slots_in_the_same_order_as_the_table() {
    let w = World::new("slots-json");
    let here = w.path("a \"q\" \\b 中文");
    fs::create_dir_all(&here).expect("worktree");
    let gone = w.path("gone");
    // Half a unit past each age, so the two runs cannot fall on different sides of a rounding step.
    fake_slot(&w, "app-1a2b3c4d", 2048, Some((&here, 5_400)));
    fake_slot(&w, "tmp-5e6f7a8b", 12, Some((&gone, 5 * 86_400 + 43_200)));
    fake_slot(&w, "old-9c0d1e2f", 300, None);
    let table = w.run(&w.root, &["slots"], &[]);
    let r = w.run(&w.root, &["slots", "--json"], &[]);
    assert_eq!((table.code(), r.code()), (0, 0), "{}", r.all());
    let parsed: Vec<Json> = r.stdout().lines().map(|l| json::parse(l).unwrap_or_else(|| panic!("not JSON: {l}"))).collect();
    let rows: Vec<String> = parsed.iter().map(row).collect();
    let out = table.stdout();
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(rows, lines[1..lines.len() - 1], "{}", r.stdout());
    let names: Vec<_> = parsed.iter().map(|s| s.get("name").str().unwrap_or_default()).collect();
    assert_eq!(names, ["old-9c0d1e2f", "tmp-5e6f7a8b", "app-1a2b3c4d"]);
    let keys: Vec<_> = parsed[0].members().iter().map(|(k, _)| k.as_str()).collect();
    assert_eq!(keys, ["name", "bytes", "idle_s", "worktree", "worktree_exists"]);
    assert_eq!((parsed[0].get("idle_s"), parsed[0].get("worktree")), (&Json::Null, &Json::Null));
}

// A39
#[test]
fn json_prints_nothing_without_slots_and_takes_no_more_arguments() {
    let w = World::new("slots-json-none");
    let r = w.run(&w.root, &["slots", "--json"], &[]);
    assert_eq!((r.code(), r.stdout().as_str()), (0, ""), "{}", r.all());
    assert_eq!(w.run(&w.root, &["slots", "--json", "x"], &[]).code(), 64);
}

// A39
#[test]
fn json_fails_when_the_slots_cannot_be_read() {
    let w = World::new("slots-json-unreadable");
    write(&w.cache().join("slots"), "not a directory");
    let r = w.run(&w.root, &["slots", "--json"], &[]);
    assert_eq!((r.code(), r.stdout().as_str()), (1, ""), "{}", r.all());
    assert!(r.stderr().contains("cannot read"), "{}", r.all());
}

/// What `agb slots for <args>` prints in `dir`, without the newline.
fn slot_for(w: &World, dir: &Path, args: &[&str]) -> String {
    let r = w.run(dir, &[&["slots", "for"], args].concat(), &[]);
    assert_eq!(r.code(), 0, "{args:?}: {}", r.all());
    r.stdout().trim_end_matches('\n').to_string()
}

// A41
#[test]
fn names_the_slot_a_command_would_build_in_without_building() {
    let w = World::new("slots-for");
    let a = repo(&w.path("one"));
    let b = w.path("one-b");
    git(&a, &["worktree", "add", "-q", &b.to_string_lossy(), "HEAD"]);
    let build = ["xcodebuild", "build", "-scheme", "App"];
    let name = slot_for(&w, &a, &build);
    assert!(name.starts_with("one-") && !name.contains('\n'), "{name}");
    assert_eq!(slot_for(&w, &b, &build), name, "another worktree of the project");
    assert_eq!(slot_for(&w, &b, &["cargo", "--offline", "test", "--", "x"]), name, "either tool");
    for as_is in [&["cargo", "fmt"][..], &["cargo"], &["xcodebuild", "-list"], &["xcodebuild", "clean", "-scheme", "App"]] {
        assert_eq!(slot_for(&w, &a, as_is), "", "{as_is:?} runs without a slot");
    }
    assert!(!w.cache().exists() && !w.path("xdg-state").exists(), "asking makes nothing");
    assert_eq!(w.build(&a, &[]).code(), 0);
    assert_eq!(slot_of(&w, "one-").file_name().expect("name").to_string_lossy(), name, "the build used that slot");
    let running = w.spawn(&a, &fake(&w, "a", "2"));
    wait_for(&w.path("a-started"));
    assert_eq!(slot_for(&w, &b, &build), name, "asked while a build holds it: answers at once");
    assert!(!w.path("a-done").exists(), "the build was still running");
    assert_eq!(Run(running.wait_with_output().expect("wait")).code(), 0);
}

// A41.1
#[test]
fn a_command_agb_would_refuse_has_no_slot_and_says_why() {
    let w = World::new("slots-for-refused");
    let a = repo(&w.path("one"));
    fs::create_dir_all(w.path("plain")).expect("mkdir");
    let refused = |dir: &Path, args: &[&str]| {
        let r = w.run(dir, &[&["slots", "for"], args].concat(), &[]);
        assert_eq!((r.code(), r.stdout().as_str()), (64, ""), "{args:?}: {}", r.all());
        assert!(r.stderr().starts_with("agb: "), "{}", r.all());
        r.stderr()
    };
    assert!(refused(&w.path("plain"), &["cargo", "build"]).contains("not in a git repository"));
    let empty = w.path("empty");
    fs::create_dir_all(&empty).expect("mkdir");
    git(&empty, &["init", "-q"]);
    assert!(refused(&empty, &["cargo", "build"]).contains("no commit yet"));
    refused(&a, &["swift", "build"]);
    refused(&a, &[]);
}
