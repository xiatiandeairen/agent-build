//! Symbolic links in the slot. A link is mirrored as a link, so from then on a path through it may
//! leave the slot, into the user's own files: a library's local checkout, a directory several
//! worktrees share. The link is the slot's; what it leads to outside the slot is not, and is never
//! removed, written, or run git in. A link that stays inside leads to files that are the slot's.
use crate::sync::remove;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

pub fn is_link(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink())
}

/// The outermost directory above `rel` that is a link in the slot: one further in may be reached
/// through it, and is then not the slot's. `rel` itself is not looked at.
fn link_above(slot: &Path, rel: &str) -> Option<PathBuf> {
    let above: Vec<&Path> = Path::new(rel).ancestors().skip(1).filter(|d| !d.as_os_str().is_empty()).collect();
    above.into_iter().rev().find(|dir| is_link(&slot.join(dir))).map(Path::to_path_buf)
}

/// Called before the slot is changed at `rel`; returns whether it may be (`is_inside`). A link above
/// `rel` that the worktree does not have there goes first: an earlier sync or a build left it, and
/// git does not report one that is ignored.
pub fn may_change(worktree: &Path, slot: &Path, rel: &str) -> io::Result<bool> {
    if let Some(dir) = link_above(slot, rel) {
        let link = slot.join(&dir);
        if fs::read_link(&link).ok() != fs::read_link(worktree.join(&dir)).ok() {
            remove(&link)?;
        }
    }
    Ok(is_inside(slot, rel))
}

/// Whether a link lies above `rel`. Git counts nothing behind a link as tracked: a tracked file it
/// reports deleted there is already gone from the slot, wherever the link leads.
pub fn is_behind(slot: &Path, rel: &str) -> bool {
    link_above(slot, rel).is_some()
}

/// Whether what is at `rel` belongs to the slot: following the links above it stays inside.
pub fn is_inside(slot: &Path, rel: &str) -> bool {
    let nearest = Path::new(rel).ancestors().skip(1).map(|dir| slot.join(dir)).find(|p| fs::symlink_metadata(p).is_ok());
    nearest.is_some_and(|dir| leads_inside(slot, &dir))
}

/// Whether `path`, all links followed, is in the slot; not when it leads nowhere.
pub fn leads_inside(slot: &Path, path: &Path) -> bool {
    let (Ok(real), Ok(slot)) = (path.canonicalize(), slot.canonicalize()) else { return false };
    real.starts_with(slot)
}
