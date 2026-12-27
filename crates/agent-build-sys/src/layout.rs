//! Settles what a sync of the files leaves open (`agent_build_core::layout`): directories the
//! worktree no longer has, and links that lead elsewhere. The record it compares with is in the
//! checkout's own git directory, so it goes when the checkout is made again.
use crate::{git, links, sync};
use agent_build_core::layout::{self, Kind, Layout, Relinked};
use agent_build_core::status::Entry;
use agent_build_core::switch::{self, Fate};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use std::{fs, io};

/// `changes` and `submodules` are the worktree's, which the slot's files already equal; `keep` are
/// the `keep_generated` paths. Returns whether files a build had made were removed.
pub fn settle(worktree: &Path, slot: &Path, changes: &[Entry], submodules: &[String], keep: &[String]) -> io::Result<bool> {
    let record = slot.join(".git/agb-layout");
    let (files, removed) = files(slot, changes, submodules)?;
    let mut now = Layout::of(&files);
    let recorded = fs::read_to_string(&record).ok();
    let mut last = Layout::parse(recorded.as_deref().unwrap_or_default());
    now.carry_over(&last, &files);
    match recorded {
        Some(_) => {
            // Xcode follows links itself; without cargo nothing needs this.
            if files.keys().any(|p| layout::package_dir(p).is_some()) {
                now.relinked(&last).iter().try_for_each(|r| read_again(slot, r))?;
            }
        }
        // A new slot, or one of an agb that kept no record and left crates' directories: cargo's
        // target directory starts anew with this agb, so only those have to go.
        None => left_crates(slot, &files)?.iter().for_each(|dir| last.add_dir(dir, true)),
    }
    // Checked out and taken away again by this sync, so no record has their directories.
    removed.iter().for_each(|(path, submodule)| last.add_dirs(path, *submodule));

    let mut lost = false;
    for (dir, unit) in last.gone(&now) {
        lost |= clear_dir(worktree, slot, &dir, unit, keep)?;
        if fs::symlink_metadata(slot.join(&dir)).is_ok_and(|m| m.is_dir()) {
            now.add_dir(&dir, unit); // still there: looked at again next time
        }
    }
    // Whole or not at all: from half a record a changed link would go unnoticed.
    let new = record.with_extension("new");
    fs::write(&new, now.text())?;
    fs::rename(new, record)?;
    Ok(lost)
}

/// Directories without a file of the worktree where a manifest takes every directory for a crate.
/// Any other may be one a build made and will not make again, so it stays.
fn left_crates(slot: &Path, files: &BTreeMap<String, Kind>) -> io::Result<Vec<String>> {
    let manifests = files.keys().filter_map(|p| Some((layout::package_dir(p)?, fs::read_to_string(slot.join(p)).ok()?)));
    let globs: Vec<String> = manifests.flat_map(|(dir, text)| layout::member_globs(dir, &text)).collect();
    if globs.is_empty() {
        return Ok(Vec::new());
    }
    let mut bare = git::bare_dirs(slot)?;
    bare.retain(|dir| globs.iter().any(|glob| layout::is_member(dir, glob)));
    Ok(bare)
}

/// The files of the checkout by path, and those the worktree removed without a commit (or whose
/// submodule it did). The slot's index is its commit; `changes` are what the worktree has besides.
#[allow(clippy::type_complexity)]
fn files(slot: &Path, changes: &[Entry], submodules: &[String]) -> io::Result<(BTreeMap<String, Kind>, Vec<(String, bool)>)> {
    let kind = |path: &str| match fs::read_link(slot.join(path)) {
        Ok(to) => Kind::Link(to.to_string_lossy().into_owned()),
        Err(_) => Kind::File,
    };
    let submodules: BTreeSet<&str> = submodules.iter().map(String::as_str).collect();
    let (mut files, mut removed) = (BTreeMap::new(), Vec::new());
    for (mode, path) in git::index(slot)? {
        match mode.as_str() {
            "160000" if !submodules.contains(path.as_str()) => removed.push((path, true)),
            "160000" => {}
            "120000" => drop(files.insert(path.clone(), kind(&path))),
            _ => drop(files.insert(path, Kind::File)),
        }
    }
    for e in changes.iter().filter(|e| !e.path.ends_with('/')) {
        if e.is_deletion() {
            files.remove(&e.path);
            removed.push((e.path.clone(), false));
        } else {
            files.insert(e.path.clone(), kind(&e.path));
        }
    }
    files.extend(submodules.into_iter().map(|path| (path.to_string(), Kind::Submodule)));
    Ok((files, removed))
}

/// Removes `dir`, which holds no file of the worktree: a unit with all that is in it, unless
/// some of it is to be kept; any other only when it is empty. Not one the worktree has too, for
/// ignored files of its own or none: cargo finds it there as well.
fn clear_dir(worktree: &Path, slot: &Path, dir: &str, unit: bool, keep: &[String]) -> io::Result<bool> {
    let full = slot.join(dir);
    let there = fs::symlink_metadata(&full).is_ok_and(|m| m.is_dir()) && links::is_inside(slot, dir);
    if !there || fs::symlink_metadata(worktree.join(dir)).is_ok() || fs::remove_dir(&full).is_ok() {
        return Ok(false);
    }
    if !unit || switch::fate(dir, keep) != Fate::Remove {
        return Ok(false);
    }
    sync::remove(&full).map(|()| true)
}

/// Has cargo look again at what it read through a link that changed. Cargo compares the time of each
/// file it recorded (its `translate_dep_info`): the file behind the link when that is in the package,
/// so the old one becomes newer; otherwise the path through the link, which now leads to the new
/// one, so that becomes newer too. Whatever read neither stays as it is. A file outside the slot is
/// the user's and keeps its time: a link that now leads to one goes unnoticed.
fn read_again(slot: &Path, link: &Relinked) -> io::Result<()> {
    let slot = slot.canonicalize()?;
    // Nothing when it leads nowhere or out of the slot.
    let behind = |to: &String| slot.join(&link.path).with_file_name("").join(to).canonicalize().ok().filter(|p| p.starts_with(&slot));
    let now = SystemTime::now();
    if let Some(old) = link.old.as_ref().and_then(behind) {
        make_newer(&old, now)?;
    }
    // Where neither a link nor a directory was, nothing was read by a path through this directory.
    let read = |new: &PathBuf| link.old.is_some() || link.was_dir || !new.is_dir();
    link.new.as_ref().and_then(behind).filter(read).map_or(Ok(()), |new| make_newer(&new, now))
}

/// Sets the time of the file at `path`, or of every file in the directory. Not of what is neither: opening
/// a pipe would wait for its other end.
fn make_newer(path: &Path, now: SystemTime) -> io::Result<()> {
    let kind = fs::symlink_metadata(path)?.file_type();
    if kind.is_file() {
        return fs::File::open(path)?.set_modified(now);
    }
    if kind.is_dir() && !path.ends_with(".git") {
        for entry in fs::read_dir(path)? {
            make_newer(&entry?.path(), now)?;
        }
    }
    Ok(())
}
