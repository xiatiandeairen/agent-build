//! Products that point into the slot, pointed at the worktree's own copy instead (D10, S7).
//! SwiftPM gives a target that uses a dynamic package a run path of `$(BUILT_PRODUCTS_DIR)/PackageFrameworks`,
//! an absolute path into the slot, ahead of `@executable_path/Frameworks`; left as it is, the
//! copy in a worktree's output would load whatever another worktree last built into the slot.
use agent_build_core::macho::{self, Head, PROBE};
use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io;
use std::os::unix::fs::{FileExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Where the slot's products are, the link that stands for the worktree's output products,
/// and that output (the link's target).
pub struct Relink<'a> {
    pub slot_products: &'a Path,
    pub link: &'a Path,
    pub output: &'a Path,
}

/// In `staging`, the copy of the slot's products that becomes `r.output`: every ad hoc signed
/// Mach-O whose run paths point into the slot's products, at a directory that has something in
/// it, now points at `r.link` instead and is signed again, and so are the bundles holding it.
/// Nothing to change: nothing is touched and the link is not made. Returns the files changed.
pub fn relink(staging: &Path, r: &Relink) -> io::Result<usize> {
    let (from, to) = (r.slot_products.to_string_lossy(), r.link.to_string_lossy());
    let mut changes = Vec::new();
    for file in files(staging)? {
        let pairs: Vec<(String, String)> = rpaths(&file)?
            .into_iter()
            .filter_map(|old| {
                let new = macho::relinked(&old, &from, &to)?;
                let rest = old[from.len()..].trim_start_matches('/');
                has_entries(&staging.join(rest)).then_some((old, new))
            })
            .collect();
        if !pairs.is_empty() && ad_hoc(&file)? {
            changes.push((file, pairs));
        }
    }
    if changes.is_empty() {
        return Ok(0);
    }
    point(r.link, r.output)?;
    let mut bundles = BTreeSet::new();
    for (file, pairs) in &changes {
        let mut args = vec!["install_name_tool".to_string()];
        pairs.iter().for_each(|(old, new)| args.extend(["-rpath".to_string(), old.clone(), new.clone()]));
        run("xcrun", &args, file)?;
        sign(file)?;
        bundles.extend(file.ancestors().skip(1).take_while(|d| *d != staging).filter(|d| is_bundle(d)).map(Path::to_path_buf));
    }
    let mut bundles: Vec<PathBuf> = bundles.into_iter().collect();
    bundles.sort_by_key(|b| std::cmp::Reverse(b.components().count()));
    for bundle in bundles.iter().filter(|b| ad_hoc(b).unwrap_or(false)) {
        sign(bundle)?;
    }
    Ok(changes.len())
}

/// Every regular file under `dir`, not following symbolic links (frameworks link `Versions/Current`).
fn files(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        for entry in fs::read_dir(&d)? {
            let entry = entry?;
            let kind = entry.file_type()?;
            if kind.is_dir() {
                todo.push(entry.path());
            } else if kind.is_file() {
                found.push(entry.path());
            }
        }
    }
    Ok(found)
}

/// The run paths of every slice of `path`; none when it is not a Mach-O file. Reads only heads.
fn rpaths(path: &Path) -> io::Result<Vec<String>> {
    let file = File::open(path)?;
    let probe = read(&file, 0, PROBE)?;
    let starts = match macho::head(&probe) {
        Head::NotMachO => return Ok(Vec::new()),
        Head::Fat(starts) => starts,
        Head::Thin { .. } => vec![0],
    };
    let mut found = Vec::new();
    for start in starts {
        let bytes = read(&file, start, PROBE)?;
        if let Head::Thin { commands_end } = macho::head(&bytes) {
            let bytes = if commands_end > bytes.len() { read(&file, start, commands_end)? } else { bytes };
            found.extend(macho::rpaths(&bytes));
        }
    }
    Ok(found)
}

fn read(file: &File, at: u64, len: usize) -> io::Result<Vec<u8>> {
    let mut buf = vec![0; len];
    let mut got = 0;
    while got < len {
        match file.read_at(&mut buf[got..], at + got as u64)? {
            0 => break,
            n => got += n,
        }
    }
    buf.truncate(got);
    Ok(buf)
}

fn has_entries(dir: &Path) -> bool {
    fs::read_dir(dir).is_ok_and(|mut entries| entries.next().is_some())
}

fn is_bundle(dir: &Path) -> bool {
    dir.extension().is_some_and(|x| ["app", "appex", "xctest", "framework"].iter().any(|b| x == *b))
}

fn ad_hoc(path: &Path) -> io::Result<bool> {
    let out = Command::new("codesign").arg("-dv").arg(path).output()?;
    Ok(macho::ad_hoc(&String::from_utf8_lossy(&out.stderr)))
}

fn sign(path: &Path) -> io::Result<()> {
    let args = ["--force", "--sign", "-", "--preserve-metadata=entitlements,identifier,flags"].map(String::from);
    run("codesign", &args, path)
}

fn run(tool: &str, args: &[String], path: &Path) -> io::Result<()> {
    let out = Command::new(tool).args(args).arg(path).output()?;
    if out.status.success() {
        return Ok(());
    }
    let why = String::from_utf8_lossy(&out.stderr);
    let name = if tool == "xcrun" { args.first().map_or(tool, String::as_str) } else { tool };
    Err(io::Error::other(format!("{name} failed on {}: {}", path.display(), why.trim())))
}

/// `link` is a symbolic link to `target`: made if missing, corrected if it points elsewhere
/// (the worktree moved, or two paths hash alike); anything else in its place is an error.
fn point(link: &Path, target: &Path) -> io::Result<()> {
    match fs::symlink_metadata(link) {
        Ok(m) if m.file_type().is_symlink() => {
            if fs::read_link(link)? == target {
                return Ok(());
            }
            fs::remove_file(link)?;
        }
        Ok(_) => return Err(io::Error::other(format!("{} is in the way of the link to {}", link.display(), target.display()))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    if let Some(parent) = link.parent() {
        fs::create_dir_all(parent)?;
    }
    symlink(target, link)
}
