//! Git-ignored paths: the ones a project declares in `.agents/agb/config.yaml` are mirrored into the
//! slot like tracked files (only differing files written, extras removed); the ones it does not
//! declare are named when a failed build was looking for them (precondition P8).
use crate::links;
use crate::sync::{copy_if_differs, remove};
use std::collections::HashSet;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

/// Mirrors each declared path from the worktree into the slot, and removes the paths an earlier
/// run declared but this one does not. One behind a link that leads out of the slot is reached
/// through that link and left alone. `record` keeps the declared list between runs.
pub fn sync(worktree: &Path, slot: &Path, declared: &[String], record: &Path) -> io::Result<usize> {
    let before = fs::read_to_string(record).unwrap_or_default();
    for gone in before.lines().filter(|p| !p.is_empty() && !declared.iter().any(|d| d == p)) {
        if links::may_change(worktree, slot, gone)? {
            remove(&slot.join(gone))?;
        }
    }
    let mut written = 0;
    for path in declared {
        if links::may_change(worktree, slot, path)? {
            written += mirror(&worktree.join(path), &slot.join(path))?;
        }
    }
    fs::write(record, declared.join("\n"))?;
    Ok(written)
}

fn mirror(src: &Path, dst: &Path) -> io::Result<usize> {
    let meta = match fs::symlink_metadata(src) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return remove(dst).map(|()| 0),
        Err(e) => return Err(e),
    };
    if !meta.is_dir() {
        // Compared by content, never skipped by size and modification time: the slot serves several
        // worktrees, so equal metadata does not mean the slot copy came from this file. A copy is
        // written with the current time, never the worktree's, so a build tool that rebuilds what is
        // newer than its last build (cargo, the Swift driver) sees the change.
        return copy_if_differs(src, dst).map(usize::from);
    }
    if fs::symlink_metadata(dst).is_ok_and(|m| !m.is_dir()) {
        remove(dst)?;
    }
    fs::create_dir_all(dst)?;
    let mut written = 0;
    let mut names = HashSet::new();
    for entry in fs::read_dir(src)? {
        let name = entry?.file_name();
        written += mirror(&src.join(&name), &dst.join(&name))?;
        names.insert(name);
    }
    for entry in fs::read_dir(dst)? {
        let name = entry?.file_name();
        if !names.contains(&name) {
            remove(&dst.join(&name))?;
        }
    }
    Ok(written)
}

/// Of the paths a failed build mentioned, what listing under `ignored_inputs` would bring into the
/// slot, measured the way sync carries paths: component by component, a symbolic link taken as a
/// link. The first component the slot lacks is named as it is (a link, a directory, a file), so
/// the whole `.xcframework` is named rather than the header an error mentioned. A link the slot
/// already has (tracked or declared) is followed to its target; so is a link named here, so its
/// target is named in the same run. A path that leaves the worktree names nothing further. Only
/// paths the worktree has are named: a file missing there too is nothing a declaration brings.
/// Only paths `may_declare` allows are named; a missing directory it refuses (one holding a path the
/// project keeps as generated) is walked into, so what the build lacks beside that path is named.
pub fn missing_in_slot(worktree: &Path, slot: &Path, mentioned: &[String], may_declare: &dyn Fn(&str) -> bool) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for p in mentioned {
        if !worktree.join(p).exists() {
            continue;
        }
        for top in declarable(worktree, slot, Path::new(p), may_declare) {
            let top = top.to_string_lossy().into_owned();
            if !out.contains(&top) {
                out.push(top);
            }
        }
    }
    out
}

/// The paths along `rel` that the slot lacks, walked one component at a time the way sync carries
/// them (see `missing_in_slot`). `cur` only ever holds real directories, so a `..` in a link's
/// target climbs from where the link points, not from where it sits.
fn declarable(worktree: &Path, slot: &Path, rel: &Path, may_declare: &dyn Fn(&str) -> bool) -> Vec<PathBuf> {
    let parts = |p: &Path| {
        p.components()
            .filter(|c| matches!(c, Component::Normal(_) | Component::ParentDir))
            .rev()
            .map(|c| c.as_os_str().to_os_string())
            .collect::<Vec<OsString>>()
    };
    let mut named: Vec<PathBuf> = Vec::new();
    let mut rest = parts(rel);
    let mut cur = PathBuf::new();
    let mut hops = 0;
    while let Some(name) = rest.pop() {
        if name == ".." {
            if !cur.pop() {
                break; // leaves the worktree
            }
            continue;
        }
        let next = cur.join(&name);
        let Ok(meta) = fs::symlink_metadata(worktree.join(&next)) else { break };
        let lacking = fs::symlink_metadata(slot.join(&next)).is_err();
        if lacking && !named.iter().any(|n| next.starts_with(n)) && may_declare(&next.to_string_lossy()) {
            named.push(next.clone());
        }
        if !meta.file_type().is_symlink() {
            cur = next;
            continue;
        }
        hops += 1;
        let Some(target) = fs::read_link(worktree.join(&next)).ok().filter(|_| hops <= 40) else { break }; // a loop
        if target.is_absolute() {
            // Outside the worktree: a copied absolute link still reaches its target, nothing to declare there.
            let Ok(inside) = target.strip_prefix(worktree) else { break };
            cur = PathBuf::new();
            rest.extend(parts(inside));
        } else {
            rest.extend(parts(&target));
        }
    }
    named
}
