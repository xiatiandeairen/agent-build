//! The slot's repository is the slot's own: a broken slot is made again instead of reaching the
//! repository around the cache, and the caller's repository variables do not follow into it.
mod support;

use std::fs;
use std::io;
use std::path::Path;
use support::*;

/// What a repository around the slot must keep: HEAD, reflog, status, index, and a file's
/// uncommitted change (a forced checkout would drop it), plus the names at its root.
fn state(repo: &Path) -> io::Result<Vec<String>> {
    let mut names = Vec::new();
    for e in fs::read_dir(repo)? {
        names.push(e?.file_name().to_string_lossy().into_owned());
    }
    names.sort();
    Ok(vec![
        git(repo, &["rev-parse", "HEAD"]),
        git(repo, &["reflog"]),
        git(repo, &["status", "--porcelain"]),
        git(repo, &["ls-files", "-s"]),
        fs::read_to_string(repo.join("notes.txt"))?,
        names.join(","),
    ])
}

fn assert_slot_is_the_worktree(w: &World, wt: &Path, label: &str) {
    let slot = w.slot_src();
    assert_eq!(git(&slot, &["rev-parse", "--show-toplevel"]), slot.to_string_lossy(), "{label}: the slot is its own repository");
    assert_eq!(git(&slot, &["rev-parse", "HEAD"]), git(wt, &["rev-parse", "HEAD"]), "{label}");
    assert_eq!(snapshot(wt), snapshot(&slot), "{label}: slot differs from worktree");
}

/// Leaves the slot's `.git` as an interrupted clone can: an empty directory, or one with only HEAD.
fn break_slot(w: &World, half_made: bool) -> io::Result<()> {
    let dot_git = w.slot_src().join(".git");
    fs::remove_dir_all(&dot_git)?;
    fs::create_dir_all(&dot_git)?;
    if half_made {
        write(&dot_git.join("HEAD"), "ref: refs/heads/main\n");
    }
    Ok(())
}

// A4.1
#[test]
fn a_broken_slot_inside_another_repository_is_made_again_and_that_repository_is_untouched() -> TestResult {
    let w = World::new("enclosing");
    // The cache lives in a repository of its own, as in a home directory kept in git.
    let home = repo(&w.path("xdg-cache"));
    write(&home.join("notes.txt"), "committed\n");
    commit_all(&home, "notes");
    write(&home.join("notes.txt"), "uncommitted\n");
    let wt = repo(&w.path("app"));
    assert_eq!(w.build(&wt, &[]).code(), 0);
    let before = state(&home)?;

    for (half_made, label) in [(false, "empty .git"), (true, ".git with only HEAD")] {
        write(&wt.join("App/A.swift"), &format!("let a = \"{label}\"\n"));
        commit_all(&wt, label);
        break_slot(&w, half_made)?;
        let r = w.build(&wt, &[]);
        assert_eq!(r.code(), 0, "{label}: {}", r.all());
        assert_eq!(state(&home)?, before, "{label}: the repository around the cache changed");
        assert_slot_is_the_worktree(&w, &wt, label);
    }
    Ok(())
}

// A4.1
#[test]
fn a_broken_slot_with_no_repository_around_it_is_made_again_on_the_next_run() -> TestResult {
    let w = World::new("broken");
    let wt = repo(&w.path("app"));
    assert_eq!(w.build(&wt, &[]).code(), 0);
    break_slot(&w, false)?;
    let r = w.build(&wt, &[]);
    assert_eq!(r.code(), 0, "{}", r.all());
    assert_slot_is_the_worktree(&w, &wt, "remade");
    Ok(())
}

// A4.2
#[test]
fn the_callers_repository_variables_do_not_reach_the_slot() {
    let w = World::new("hookenv");
    let wt = repo(&w.path("app"));
    assert_eq!(w.build(&wt, &[]).code(), 0);
    write(&wt.join("App/A.swift"), "let a = 10\n");
    commit_all(&wt, "a10"); // the slot has to move to this commit
    // As `git commit -a` leaves things for its pre-commit hook: the commit being made is in
    // .git/index.lock, and GIT_INDEX_FILE points there.
    write(&wt.join("App/B.swift"), "let b = 20\n");
    git(&wt, &["add", "-A"]);
    let lock = wt.join(".git/index.lock");
    fs::copy(wt.join(".git/index"), &lock).expect("index.lock");
    let staged = fs::read(&lock).expect("read index.lock");

    let env = [("GIT_INDEX_FILE", lock.to_string_lossy().into_owned()), ("GIT_DIR", wt.join(".git").to_string_lossy().into_owned())];
    let r = w.build(&wt, &env);
    assert_eq!(r.code(), 0, "{}", r.all());
    assert!(fs::read(&lock).expect("read index.lock") == staged, "the commit being made was rewritten");
    fs::remove_file(&lock).expect("rm index.lock");
    assert_slot_is_the_worktree(&w, &wt, "hook environment");
}
