//! `agb slots` lists what agb keeps on disk and removes slots no build is using.
#![allow(clippy::expect_used)] // test helpers: a failed setup step should stop the test with its message
mod support;

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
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
