//! Git-ignored paths: the ones a project declares in `.agents/agent-build/config.yaml` are mirrored into the
//! slot like tracked files (only differing files written, extras removed); the ones it does not
//! declare are named when a failed build was looking for them (precondition P8).
use crate::sync::{copy_if_differs, remove};
use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::Path;

/// Mirrors each declared path from the worktree into the slot, and removes the paths an earlier
/// run declared but this one does not. `record` keeps the declared list between runs.
pub fn sync(worktree: &Path, slot: &Path, declared: &[String], record: &Path) -> io::Result<usize> {
    let before = fs::read_to_string(record).unwrap_or_default();
    for gone in before.lines().filter(|p| !p.is_empty() && !declared.iter().any(|d| d == p)) {
        remove(&slot.join(gone))?;
    }
    let mut written = 0;
    for path in declared {
        written += mirror(&worktree.join(path), &slot.join(path))?;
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

/// Of the paths a failed build mentioned, those the worktree has and the slot does not. Sync makes
/// tracked and non-ignored files equal, so these are git-ignored (in the repository or any
/// submodule) or inside a nested repository sync leaves out; no need to ask git which. Each is
/// named as listing it under `ignored_inputs` would bring it: through symbolic links to the real
/// path, and up to the topmost directory missing from the slot (the whole `.xcframework`, not
/// the header an error named).
pub fn missing_in_slot(worktree: &Path, slot: &Path, mentioned: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for p in mentioned {
        let Some(real) = worktree.join(p).canonicalize().ok().and_then(|r| r.strip_prefix(worktree).ok().map(Path::to_path_buf)) else {
            continue; // not in the worktree either, or outside it: nothing a declaration would bring
        };
        if real.as_os_str().is_empty() || slot.join(&real).exists() {
            continue;
        }
        let mut top = real.as_path();
        while let Some(parent) = top.parent().filter(|d| !d.as_os_str().is_empty() && !slot.join(d).exists()) {
            top = parent;
        }
        let top = top.to_string_lossy().into_owned();
        if !out.contains(&top) {
            out.push(top);
        }
        if out.len() == 5 {
            break;
        }
    }
    out
}
