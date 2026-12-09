//! Products that point into the slot, pointed at the worktree's own copy instead (D10, S7).
//! SwiftPM gives a target that uses a dynamic package a run path of `$(BUILT_PRODUCTS_DIR)/PackageFrameworks`,
//! an absolute path into the slot, ahead of `@executable_path/Frameworks`; left as it is, the
//! copy in a worktree's output would load whatever another worktree last built into the slot.
use crate::deliver::copy;
use crate::sync::remove;
use agent_build_core::macho::{self, Head, PROBE, Signature};
use std::collections::{BTreeMap, BTreeSet};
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

/// In `staging`, the copy of the slot's products that becomes `r.output`: every signed Mach-O that
/// runs on this Mac and whose run paths point into the slot's products, at a directory that has
/// something in it, now points at `r.link` instead, and it and the bundles holding it are signed
/// again the way they were: ad hoc, or with the same certificate. When a certificate cannot sign
/// again (not in the keychain, the keychain locked), that bundle or file is left as built and a
/// line says why; the build still hands over its products. Nothing to change: nothing is touched
/// and the link is not made. Returns those lines.
pub fn relink(staging: &Path, r: &Relink) -> io::Result<Vec<String>> {
    let (from, to) = (r.slot_products.to_string_lossy(), r.link.to_string_lossy());
    let mut groups: BTreeMap<PathBuf, Vec<Change>> = BTreeMap::new();
    for file in files(staging)? {
        let slices = heads(&file)?;
        if macho::device_only(&slices.iter().map(|s| macho::platform(s)).collect::<Vec<_>>()) {
            continue;
        }
        let pairs: Vec<(String, String)> = slices
            .iter()
            .flat_map(|s| macho::rpaths(s))
            .filter_map(|old| {
                let new = macho::relinked(&old, &from, &to)?;
                let rest = old[from.len()..].trim_start_matches('/');
                has_entries(&staging.join(rest)).then_some((old, new))
            })
            .collect();
        if pairs.is_empty() {
            continue;
        }
        let bundles = bundles(&file, staging);
        let root = bundles.last().cloned().unwrap_or_else(|| file.clone());
        groups.entry(root).or_default().push(Change { file, pairs, bundles });
    }
    let mut kept = Vec::new();
    let mut linked = false;
    for (root, changes) in &groups {
        let Some(plan) = plan(changes)? else { continue };
        if let Err(why) = plan.blocked() {
            kept.push(note(r, staging, root, &why));
            continue;
        }
        if let Err(why) = apply(&plan)? {
            restore(r.slot_products, staging, root)?;
            kept.push(note(r, staging, root, &why));
        } else if !linked {
            point(r.link, r.output)?;
            linked = true;
        }
    }
    Ok(kept)
}

/// One file to point at the link: its run paths (old, new) and the bundles holding it, deepest first.
struct Change {
    file: PathBuf,
    pairs: Vec<(String, String)>,
    bundles: Vec<PathBuf>,
}

/// What one bundle (or a file in none) needs: the files to change, and everything to sign again
/// in order, deepest first, each with how.
struct Plan {
    files: Vec<(PathBuf, Vec<(String, String)>)>,
    signs: Vec<(PathBuf, Signer)>,
}

enum Signer {
    AdHoc,
    /// The SHA-1 of the certificate that signed it, and its name for messages.
    Identity(String, String),
    /// Signed with a certificate agb cannot name: why.
    Unknown(String),
}

impl Plan {
    fn blocked(&self) -> Result<(), String> {
        match self.signs.iter().find_map(|(_, s)| if let Signer::Unknown(why) = s { Some(why) } else { None }) {
            Some(why) => Err(why.clone()),
            None => Ok(()),
        }
    }
}

/// How each file and bundle of a group is signed; `None` when no file in it is signed (nothing
/// to keep valid, so nothing changed, as before D10 covered certificates).
fn plan(changes: &[Change]) -> io::Result<Option<Plan>> {
    let mut files = Vec::new();
    let mut signs = Vec::new();
    for c in changes {
        if let Some(s) = signer(&c.file)? {
            files.push((c.file.clone(), c.pairs.clone()));
            signs.push((c.file.clone(), s));
        }
    }
    if files.is_empty() {
        return Ok(None);
    }
    let mut bundles: Vec<PathBuf> = changes.iter().flat_map(|c| c.bundles.iter().cloned()).collect::<BTreeSet<_>>().into_iter().collect();
    bundles.sort_by_key(|b| std::cmp::Reverse(b.components().count()));
    for bundle in bundles {
        if let Some(s) = signer(&bundle)? {
            signs.push((bundle, s));
        }
    }
    Ok(Some(Plan { files, signs }))
}

/// Points the files at the link and signs everything again; `Err(why)` when a certificate could
/// not sign, after which the group is half changed and must be restored. Anything else failing
/// is an error of the copy, as an ad hoc signature or `install_name_tool` only fails when the
/// machine does.
fn apply(plan: &Plan) -> io::Result<Result<(), String>> {
    for (file, pairs) in &plan.files {
        let mut args = vec!["install_name_tool".to_string()];
        pairs.iter().for_each(|(old, new)| args.extend(["-rpath".to_string(), old.clone(), new.clone()]));
        run("xcrun", &args, file)?;
    }
    for (path, signer) in &plan.signs {
        match signer {
            Signer::AdHoc => sign(path, "-")?,
            Signer::Identity(sha1, name) => {
                if let Err(e) = sign(path, sha1) {
                    return Ok(Err(format!("{name} could not sign it again: {e}")));
                }
            }
            Signer::Unknown(why) => return Ok(Err(why.clone())),
        }
    }
    Ok(Ok(()))
}

fn note(r: &Relink, staging: &Path, root: &Path, why: &str) -> String {
    let shown = r.output.join(root.strip_prefix(staging).unwrap_or(root));
    format!("{} still loads libraries from the slot, where another worktree's build can replace them: {why}", shown.display())
}

/// `root` in `staging` is the slot's copy again, cloned as `publish` made it.
fn restore(slot_products: &Path, staging: &Path, root: &Path) -> io::Result<()> {
    let from = slot_products.join(root.strip_prefix(staging).unwrap_or(root));
    for flags in [&["-cR"][..], &["-R"][..]] {
        remove(root)?;
        if copy(flags, &from, root)? {
            return Ok(());
        }
    }
    remove(root)?;
    Err(io::Error::other(format!("cp could not copy {} back", from.display())))
}

/// The bundles holding `file` inside `staging`, deepest first.
fn bundles(file: &Path, staging: &Path) -> Vec<PathBuf> {
    file.ancestors().skip(1).take_while(|d| *d != staging).filter(|d| is_bundle(d)).map(Path::to_path_buf).collect()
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

/// The head of every slice of `path`, from its header to the end of its load commands; none
/// when it is not a Mach-O file. Reads only heads.
fn heads(path: &Path) -> io::Result<Vec<Vec<u8>>> {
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
            found.push(if commands_end > bytes.len() { read(&file, start, commands_end)? } else { bytes });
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

/// How `path` is signed and so how to sign it again; `None` when it is not signed.
fn signer(path: &Path) -> io::Result<Option<Signer>> {
    let out = Command::new("codesign").arg("-dvv").arg(path).output()?;
    Ok(match macho::signature(&String::from_utf8_lossy(&out.stderr)) {
        Signature::AdHoc => Some(Signer::AdHoc),
        Signature::Unsigned => None,
        Signature::Identity(name) => {
            let name = if name.is_empty() { "the certificate it was signed with".to_string() } else { name };
            Some(match leaf(path)? {
                Some(cert) => Signer::Identity(macho::fingerprint(&cert), name),
                None => Signer::Unknown(format!("codesign shows no certificate for {name}")),
            })
        }
    })
}

/// The certificate that signed `path` (the first `codesign --extract-certificates` writes), read
/// from a directory of its own that is removed again.
fn leaf(path: &Path) -> io::Result<Option<Vec<u8>>> {
    let dir = std::env::temp_dir().join(format!("agb-certificates-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir)?;
    let prefix = dir.join("c");
    let ok = Command::new("codesign").arg("-d").arg(format!("--extract-certificates={}", prefix.display())).arg(path).output()?;
    let cert = if ok.status.success() { fs::read(dir.join("c0")).ok() } else { None };
    fs::remove_dir_all(&dir)?;
    Ok(cert)
}

/// Signs `path` again as `identity` (`-` for ad hoc, or a certificate's SHA-1), keeping what the
/// build gave it. `--timestamp=none`, as Xcode signs a Debug build, so nothing is asked of Apple.
fn sign(path: &Path, identity: &str) -> io::Result<()> {
    let args = ["--force", "--sign", identity, "--timestamp=none", "--preserve-metadata=entitlements,identifier,flags"].map(String::from);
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
