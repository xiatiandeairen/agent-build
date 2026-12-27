//! Make the slot hold the same files as the worktree: same commit, same uncommitted changes, and
//! each initialised submodule at the same commit with the same changes. Only files whose content
//! (or type, or executable bit) differs are written, so Xcode's incremental build sees untouched
//! files as untouched.
//!
//! What is mirrored is the files, not git's own state around them: the slot and its submodules
//! sit on a detached HEAD whatever branch the worktree is on, and a submodule pointer that is
//! staged but not committed is not staged in the slot (the submodule's files are still at the
//! commit the worktree has checked out). A build script that reads the branch or the index sees
//! the slot's state, not the worktree's.
use crate::{git, layout, links};
use agent_build_core::status::Entry;
use agent_build_core::switch::{self, Fate};
use std::collections::HashSet;
use std::fs;
use std::io;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;

/// What a sync did.
#[derive(Debug, Default)]
pub struct Synced {
    /// Files written.
    pub written: usize,
    /// Files a build had made in the slot may be gone: ignored files were removed, or a checkout
    /// was made again. What a build keeps outside `source/` (cargo's record that a build script
    /// ran) is still there, so `rerun_build_scripts` has to follow.
    pub lost_build_outputs: bool,
}

/// With `clear`, the slot has changed hands: git-ignored files not among these declared paths are
/// removed, in each submodule too (`switch`). `keep` are the paths a build made that are never removed.
pub fn sync(worktree: &Path, slot: &Path, clear: Option<&[String]>, keep: &[String]) -> io::Result<Synced> {
    remove_stale_locks(&slot.join(".git"))?;
    let want = git::head(worktree)?;
    // Whether the slot is usable is not checked beforehand: reading its HEAD from `<slot>/.git` fails
    // for a missing, half-made or broken slot, which is then made again (git.rs says why it is
    // named, not found). A fresh clone has HEAD at some commit but an empty index, so it always
    // needs a checkout.
    let mut lost = false;
    let have = match git::slot_head(slot) {
        Ok(sha) => Some(sha),
        Err(_) => {
            remove(slot)?;
            git::clone_local(&git::common_dir(worktree)?, slot)?;
            lost = true;
            None
        }
    };
    if have.as_deref() != Some(want.as_str()) {
        if !git::has_commit(slot, &want) {
            git::fetch_head(slot, worktree)?;
        }
        git::checkout(slot, &want)?;
    }
    let changes = git::status(worktree)?;
    let mut written = overlay(worktree, slot, &changes)?;
    if let Some(declared) = clear {
        for path in git::ignored(slot)? {
            lost |= prune(slot, &path, declared)?;
        }
    }
    let submodules = git::gitlinks(worktree)?;
    lost |= layout::settle(worktree, slot, &changes, &submodules, keep)?;
    for path in submodules {
        if !links::may_change(worktree, slot, &path)? {
            continue;
        }
        let declared = clear.map(|d| switch::under(d, &path));
        let sub = submodule(&worktree.join(&path), &slot.join(&path), declared.as_deref(), &switch::under(keep, &path))?;
        written += sub.written;
        lost |= sub.lost_build_outputs;
    }
    Ok(Synced { written, lost_build_outputs: lost })
}

/// Makes cargo run the build scripts of the packages in the slot and its initialised submodules
/// again: each script's modification time becomes now (`switch::build_script` says why). Cargo then
/// recompiles the script, runs it, and rebuilds its package and what depends on it; a project with
/// no ignored files in its source tree never gets here. A script a link leads to outside the slot is
/// the user's file and keeps its time.
pub fn rerun_build_scripts(worktree: &Path, slot: &Path) -> io::Result<()> {
    let now = std::time::SystemTime::now();
    for manifest in git::cargo_manifests(slot)?.into_iter().filter(|m| links::is_inside(slot, m)) {
        // A manifest that is gone (its crate deleted or moved, not committed), or that cargo could not
        // read either (test data), has no script to run. One the build needs, cargo reports itself.
        let Ok(text) = fs::read_to_string(slot.join(&manifest)) else { continue };
        let Some(script) = switch::build_script(&text) else { continue };
        let dir = Path::new(&manifest).parent().unwrap_or(Path::new(""));
        let script = slot.join(dir).join(script);
        // Nor is there one to touch when it does not exist: `build.rs` is only the default.
        if links::leads_inside(slot, &script) {
            fs::File::open(script)?.set_modified(now)?;
        }
    }
    for path in git::gitlinks(worktree)?.into_iter().filter(|p| links::leads_inside(slot, &slot.join(p))) {
        if git::is_own_checkout(&worktree.join(&path)) {
            rerun_build_scripts(&worktree.join(&path), &slot.join(&path))?;
        }
    }
    Ok(())
}

/// Removes the ignored `path` unless it is declared or holds a declared path. A repository of its
/// own inside a directory being sorted is left alone, as git leaves it (N14); a link is only a
/// link, whatever it points to. Returns whether it removed anything.
fn prune(slot: &Path, path: &str, declared: &[String]) -> io::Result<bool> {
    let full = slot.join(path);
    let is_dir = fs::symlink_metadata(&full).is_ok_and(|m| m.is_dir());
    match switch::fate(path, declared) {
        Fate::Keep => Ok(false),
        Fate::Remove if is_dir && full.join(".git").exists() => Ok(false),
        Fate::Remove => remove(&full).map(|()| true),
        Fate::Descend if !is_dir => remove(&full).map(|()| true),
        Fate::Descend => {
            let mut removed = false;
            for entry in fs::read_dir(&full)? {
                removed |= prune(slot, &format!("{path}/{}", entry?.file_name().to_string_lossy()), declared)?;
            }
            Ok(removed)
        }
    }
}

/// Uncommitted state: undo the slot's own changes the worktree does not have, then copy the worktree's
/// (`wanted`).
fn overlay(worktree: &Path, slot: &Path, wanted: &[Entry]) -> io::Result<usize> {
    let wanted_paths: HashSet<&str> = wanted.iter().map(|e| e.path.as_str()).collect();
    let mut restore = Vec::new();
    for e in git::slot_status(slot)? {
        if wanted_paths.contains(e.path.as_str()) {
            continue;
        }
        if e.is_untracked() {
            remove(&slot.join(&e.path))?;
        } else {
            restore.push(e.path);
        }
    }
    git::restore(slot, &restore)?;
    let mut written = restore.len();
    // `dir/` is an untracked nested repository: a separate repository, which git does not look into either.
    for e in wanted.iter().filter(|e| !e.path.ends_with('/')) {
        let ours = links::may_change(worktree, slot, &e.path)?;
        if e.is_deletion() {
            if !links::is_behind(slot, &e.path) {
                remove(&slot.join(&e.path))?;
            }
        } else if ours && copy_if_differs(&worktree.join(&e.path), &slot.join(&e.path))? {
            written += 1;
        }
    }
    Ok(written)
}

/// An initialised submodule is mirrored recursively; an uninitialised one stays empty in the slot.
/// The slot's side needs no check: `sync` makes a submodule slot that is not a usable checkout of
/// its own (the empty directory git leaves for a gitlink, say) again. A link in its place, which
/// git does not report, goes first: the sync would run git in the checkout it leads to.
fn submodule(src: &Path, dst: &Path, clear: Option<&[String]>, keep: &[String]) -> io::Result<Synced> {
    if links::is_link(dst) {
        remove(dst)?;
    }
    if git::is_own_checkout(src) {
        return sync(src, dst, clear, keep);
    }
    if dst.join(".git").exists() {
        remove(dst)?;
        fs::create_dir_all(dst)?;
        return Ok(Synced { written: 0, lost_build_outputs: true });
    }
    Ok(Synced::default())
}

/// Lock files a killed git left in the slot's git directory (`index.lock`, `HEAD.lock`, under
/// `refs/` ...): git removes its own unless it was killed outright, and stops at a leftover one for
/// good. The slot is locked and every process it started holds that lock (lock.rs), so no git is
/// working here and any such file is stale; GitLab Runner removes the same before each fetch.
/// `objects/` is skipped: git keeps no lock files there and it is the largest part.
fn remove_stale_locks(dir: &Path) -> io::Result<()> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    for entry in entries {
        let entry = entry?;
        let path = entry.path();
        if entry.file_type()?.is_dir() {
            if entry.file_name() != "objects" {
                remove_stale_locks(&path)?;
            }
        } else if path.extension().is_some_and(|x| x == "lock") {
            fs::remove_file(&path)?;
        }
    }
    Ok(())
}

pub fn remove(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        // A read-only directory inside (a tool's own cache, say) stops the removal: made writable
        // first, as `chmod -R u+w` before `rm -rf`, or the slot could never be cleared or made again.
        Ok(m) if m.is_dir() => fs::remove_dir_all(path).or_else(|e| {
            if e.kind() != io::ErrorKind::PermissionDenied {
                return Err(e);
            }
            make_writable(path)?;
            fs::remove_dir_all(path)
        }),
        Ok(_) => fs::remove_file(path),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

/// Gives the owner write access to `dir` and every directory under it (what removing entries needs).
fn make_writable(dir: &Path) -> io::Result<()> {
    let mode = fs::symlink_metadata(dir)?.permissions().mode();
    fs::set_permissions(dir, fs::Permissions::from_mode(mode | 0o700))?;
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            make_writable(&entry.path())?;
        }
    }
    Ok(())
}

/// Writes `dst` only when it differs from `src`. Returns whether it wrote.
pub fn copy_if_differs(src: &Path, dst: &Path) -> io::Result<bool> {
    let meta = fs::symlink_metadata(src)?;
    let current = fs::symlink_metadata(dst).ok();
    if meta.file_type().is_symlink() {
        let target = fs::read_link(src)?;
        if current.as_ref().is_some_and(|m| m.file_type().is_symlink()) && fs::read_link(dst)? == target {
            return Ok(false);
        }
        remove(dst)?;
        make_parent(dst)?;
        symlink(target, dst)?;
        return Ok(true);
    }
    let bytes = fs::read(src)?;
    let mode = meta.permissions().mode() & 0o777;
    if let Some(m) = &current {
        if m.is_file() && m.permissions().mode() & 0o777 == mode && fs::read(dst)? == bytes {
            return Ok(false);
        }
        if !m.is_file() {
            remove(dst)?;
        }
    }
    make_parent(dst)?;
    fs::write(dst, &bytes)?;
    fs::set_permissions(dst, fs::Permissions::from_mode(mode))?;
    Ok(true)
}

fn make_parent(path: &Path) -> io::Result<()> {
    match path.parent() {
        Some(p) => fs::create_dir_all(p),
        None => Ok(()),
    }
}

/// Tracked files the build itself changed in the slot (precondition P5): the slot differs from
/// the worktree although sync had made them equal.
pub fn rewritten_by_build(worktree: &Path, slot: &Path) -> io::Result<Vec<String>> {
    let mut out = Vec::new();
    for e in git::slot_status(slot)? {
        if e.is_untracked() {
            continue;
        }
        let same = match (fs::read(worktree.join(&e.path)), fs::read(slot.join(&e.path))) {
            (Ok(a), Ok(b)) => a == b,
            (Err(_), Err(_)) => true,
            _ => false,
        };
        if !same {
            out.push(e.path);
        }
    }
    Ok(out)
}
