//! `agb builds` says who is building now and how many wait for the same project.
#![allow(clippy::expect_used)] // test helpers: a failed setup step should stop the test with its message
mod support;

use agent_build_core::json::{self, Json};
use std::fs;
use std::path::Path;
use std::process::{Child, Command};
use std::time::{Duration, Instant};
use support::*;

fn fake(w: &World, name: &str, sleep: &str) -> Vec<(&'static str, String)> {
    let p = |s: &str| w.path(&format!("{name}-{s}")).to_string_lossy().into_owned();
    vec![("FAKE_SLEEP", sleep.to_string()), ("FAKE_STARTED", p("started")), ("FAKE_DONE", p("done"))]
}

fn until(what: &str, mut ready: impl FnMut() -> bool) {
    let start = Instant::now();
    while !ready() {
        assert!(start.elapsed() < Duration::from_secs(20), "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Every build as (project, worktree, how many wait).
fn builds(w: &World) -> Vec<(String, String, u64)> {
    let r = w.run(&w.root, &["builds", "--json"], &[]);
    assert_eq!(r.code(), 0, "{}", r.all());
    let text = |v: &Json| v.str().unwrap_or_default().to_string();
    let parsed = r.stdout().lines().map(|l| json::parse(l).expect("each line is JSON")).collect::<Vec<_>>();
    parsed.iter().map(|b| (text(b.get("project")), text(b.get("worktree")), b.get("waiting").num().expect("waiting") as u64)).collect()
}

fn started(w: &World, dir: &Path, name: &str, sleep: &str) -> Child {
    let child = w.spawn(dir, &fake(w, name, sleep));
    until(name, || w.path(&format!("{name}-started")).exists());
    child
}

fn kill(child: &mut Child) {
    child.kill().expect("kill -9");
    child.wait().expect("reap");
}

fn worktree(w: &World, of: &Path, name: &str) -> std::path::PathBuf {
    let dir = w.path(name);
    git(of, &["worktree", "add", "-q", &dir.to_string_lossy(), "HEAD"]);
    dir
}

// A40
#[test]
fn lists_each_build_with_how_many_wait_for_it() {
    let w = World::new("builds-list");
    let (one, two) = (repo(&w.path("one")), repo(&w.path("two")));
    let (second, third) = (worktree(&w, &one, "one-b"), worktree(&w, &one, "one-c"));
    assert_eq!(builds(&w), [], "no build was ever run");
    let first = started(&w, &one, "a", "6");
    let other = started(&w, &two, "b", "6");
    let row = |dir: &Path, project: &str, waiting| (project.to_string(), dir.to_string_lossy().into_owned(), waiting);
    assert_eq!(builds(&w), [row(&one, "one", 0), row(&two, "two", 0)]);
    let mut waiters = [w.spawn(&second, &fake(&w, "c", "0")), w.spawn(&third, &fake(&w, "d", "0"))];
    until("two waiting", || builds(&w).first().is_some_and(|b| b.2 == 2));
    let table = w.run(&w.root, &["builds"], &[]).stdout();
    assert!(table.contains("one") && table.contains("2 waiting") && table.lines().count() == 2, "{table}");
    kill(&mut waiters[0]);
    assert_eq!(builds(&w), [row(&one, "one", 1), row(&two, "two", 0)], "a killed waiter no longer waits");
    for done in [first, other] {
        assert_eq!(Run(done.wait_with_output().expect("wait")).code(), 0);
    }
    assert!(waiters[1].wait().expect("wait").success());
    assert_eq!(builds(&w), []);
    assert_eq!(w.run(&w.root, &["builds"], &[]).stdout(), "agb: nothing is building\n");
}

// A40.2
#[test]
fn a_killed_build_is_listed_until_what_it_started_has_exited() {
    let w = World::new("builds-killed");
    let one = repo(&w.path("one"));
    let mut build = started(&w, &one, "a", "3");
    kill(&mut build);
    assert_eq!(builds(&w).len(), 1, "xcodebuild still works in the slot");
    until("the build to be gone", || builds(&w).is_empty());
}

// A40.3
#[test]
fn looking_never_takes_the_lock_from_a_build() {
    let w = World::new("builds-look");
    let one = repo(&w.path("one"));
    assert_eq!(w.build(&one, &[]).code(), 0);
    let stop = w.path("stop");
    let mut look: Vec<Child> = (0..3)
        .map(|_| {
            let script = "while [ ! -e \"$STOP\" ]; do \"$AGB\" builds --json >/dev/null || exit 9; done";
            let mut c = Command::new("/bin/sh");
            let agb = w.command(&w.root, &[]);
            c.args(["-c", script]).env("STOP", &stop).env("AGB", agb.get_program());
            for (k, v) in agb.get_envs() {
                if let Some(v) = v {
                    c.env(k, v);
                }
            }
            c.spawn().expect("sh")
        })
        .collect();
    let runs: Vec<Run> = (0..8).map(|_| w.build(&one, &[])).collect();
    fs::write(&stop, "").expect("stop");
    for c in &mut look {
        assert!(c.wait().expect("wait").success(), "agb builds failed while builds came and went");
    }
    for r in runs {
        assert_eq!(r.code(), 0, "{}", r.all());
        assert!(!r.stderr().contains("waiting for the slot"), "{}", r.all());
    }
}

// A40.4
#[test]
fn a_slot_being_removed_is_no_build() {
    let w = World::new("builds-remove");
    let one = repo(&w.path("one"));
    assert_eq!(w.build(&one, &[]).code(), 0);
    let slot = fs::read_dir(w.cache().join("slots")).expect("slots").next().expect("one slot").expect("entry").path();
    for n in 0..20_000 {
        write(&slot.join(format!("many/{}/{n}", n % 100)), "");
    }
    let name = slot.file_name().expect("name").to_string_lossy().into_owned();
    let mut removal = w.command(&w.root, &[]).args(["slots", "remove", &name]).spawn().expect("remove");
    let mut looks = 0;
    while removal.try_wait().expect("poll").is_none() {
        assert_eq!(builds(&w), []);
        looks += 1;
    }
    assert!(looks > 1 && !slot.exists(), "looked {looks} times while the slot was removed");
}

// A40
#[test]
fn fails_when_the_records_cannot_be_read() {
    let w = World::new("builds-unreadable");
    write(&w.path("xdg-state/agent-build/slots"), "not a directory");
    let r = w.run(&w.root, &["builds", "--json"], &[]);
    assert_eq!((r.code(), r.stdout().as_str()), (1, ""), "{}", r.all());
    assert!(r.stderr().contains("cannot read"), "{}", r.all());
    assert_eq!(w.run(&w.root, &["builds", "x"], &[]).code(), 64);
}

// A40.5
#[test]
fn counts_waiters_in_whatever_order_they_came() {
    let w = World::new("builds-order");
    let one = repo(&w.path("one"));
    let mut build = started(&w, &one, "a", "8");
    let held = w.path("xdg-state/agent-build/slots");
    let slot = fs::read_dir(&held).expect("records").next().expect("a slot").expect("entry").path();
    // Stand-ins for waiting builds: a build cannot choose its process id, and only that decides the byte.
    let script = "import fcntl,sys,time\nf=open(sys.argv[1],'a+')\nfcntl.lockf(f,fcntl.LOCK_EX,1,int(sys.argv[2]))\nprint(1,flush=True)\ntime.sleep(60)";
    let mut waiting = Vec::new();
    for byte in ["500", "300", "400", "301"] {
        let mut child = Command::new("python3")
            .args(["-I", "-c", script, &slot.join("waiting").to_string_lossy(), byte])
            .stdout(std::process::Stdio::piped())
            .spawn()
            .expect("python3");
        std::io::Read::read_exact(child.stdout.as_mut().expect("piped"), &mut [0]).expect("locked");
        waiting.push(child);
    }
    let count = builds(&w).first().map(|b| b.2);
    waiting.iter_mut().for_each(kill);
    assert_eq!(count, Some(4));
    build.wait().expect("the build ends");
}
