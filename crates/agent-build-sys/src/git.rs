//! Git commands. Reads of the caller's worktree use --no-optional-locks so they never rewrite its
//! index; hooks are disabled; nothing here talks to a remote (fetches and clones use local paths).
//!
//! The caller's side is found the way git finds it, from a directory and the caller's environment.
//! A slot is never found that way: its repository is named (`<slot>/.git`), and the variables that
//! point git at the caller's repository are removed. Found from a directory, a slot whose `.git`
//! is empty or half made resolves to whatever repository encloses the cache (a home directory kept
//! in git), and `GIT_INDEX_FILE` set by `git commit` for its hooks makes the slot's checkout write
//! the caller's commit; named, a broken slot fails, and `sync` makes it again.
use agent_build_core::status::{self, Entry};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

/// Which repository a command acts on.
#[derive(Clone, Copy)]
enum At<'a> {
    /// The caller's: found from this directory, with the caller's environment.
    Caller(&'a Path),
    /// A slot checkout: `<dir>/.git` and `<dir>`, named; the caller's repository variables removed.
    Slot(&'a Path),
    /// No repository yet (a clone runs here); the caller's repository variables removed.
    Outside(&'a Path),
}

/// The variables that tie git to one repository, as git lists them for a hook that works on
/// another repository (githooks(5)): `GIT_DIR`, `GIT_WORK_TREE`, `GIT_INDEX_FILE`, ...
fn local_env_vars() -> &'static [String] {
    static VARS: OnceLock<Vec<String>> = OnceLock::new();
    VARS.get_or_init(|| {
        let out = Command::new("git").args(["rev-parse", "--local-env-vars"]).stdin(Stdio::null()).output();
        out.ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).lines().map(String::from).collect())
            .unwrap_or_default()
    })
}

fn git(at: At, args: &[&str], stdin: Option<&[u8]>) -> io::Result<Vec<u8>> {
    let mut cmd = Command::new("git");
    let dir = match at {
        At::Caller(dir) => dir,
        At::Slot(dir) | At::Outside(dir) => {
            // After SIGTERM no git starts in the slot: the one running stops with the signal and
            // cleans up after itself, and a new one would not have had it (aq kills the group 10 s
            // after the SIGTERM, which leaves that git's lock files behind).
            if let Some(sig) = crate::signals::pending() {
                return Err(io::Error::other(format!("stopped by signal {sig}")));
            }
            for var in local_env_vars() {
                cmd.env_remove(var);
            }
            if let At::Slot(_) = at {
                cmd.arg(format!("--git-dir={}", dir.join(".git").display())).arg(format!("--work-tree={}", dir.display()));
            }
            dir
        }
    };
    let mut child = cmd
        .args(["--no-optional-locks", "-c", "core.hooksPath=/dev/null", "-c", "advice.detachedHead=false"])
        .args(args)
        .current_dir(dir)
        .stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    if let (Some(input), Some(mut pipe)) = (stdin, child.stdin.take()) {
        pipe.write_all(input)?;
    }
    let out = child.wait_with_output()?;
    if out.status.success() {
        Ok(out.stdout)
    } else {
        let msg = String::from_utf8_lossy(&out.stderr);
        Err(io::Error::other(format!("git {} in {}: {}", args.join(" "), dir.display(), msg.trim())))
    }
}

fn text(at: At, args: &[&str]) -> io::Result<String> {
    Ok(String::from_utf8_lossy(&git(at, args, None)?).trim_end_matches('\n').to_string())
}

/// Root of the worktree containing `dir`, as a physical path.
pub fn toplevel(dir: &Path) -> io::Result<PathBuf> {
    PathBuf::from(text(At::Caller(dir), &["rev-parse", "--show-toplevel"])?).canonicalize()
}

/// `dir` relative to its worktree root: "" or "Modules/".
pub fn prefix(dir: &Path) -> io::Result<String> {
    text(At::Caller(dir), &["rev-parse", "--show-prefix"])
}

/// The main repository's git directory, shared by all its worktrees.
pub fn common_dir(dir: &Path) -> io::Result<PathBuf> {
    Ok(PathBuf::from(text(At::Caller(dir), &["rev-parse", "--path-format=absolute", "--git-common-dir"])?))
}

pub fn origin(dir: &Path) -> Option<String> {
    text(At::Caller(dir), &["config", "--get", "remote.origin.url"]).ok().filter(|s| !s.is_empty())
}

pub fn head(dir: &Path) -> io::Result<String> {
    text(At::Caller(dir), &["rev-parse", "--verify", "HEAD"])
}

/// The slot's HEAD, read from `<slot>/.git` only: fails when the slot is missing, half made or broken,
/// or when HEAD names a commit the slot does not have (its objects were lost).
pub fn slot_head(slot: &Path) -> io::Result<String> {
    text(At::Slot(slot), &["rev-parse", "--verify", "HEAD^{commit}"])
}

const STATUS: [&str; 6] = ["status", "--porcelain=v1", "-z", "--untracked-files=all", "--ignore-submodules=all", "--no-renames"];

pub fn status(dir: &Path) -> io::Result<Vec<Entry>> {
    Ok(status::parse(&String::from_utf8_lossy(&git(At::Caller(dir), &STATUS, None)?)))
}

pub fn slot_status(slot: &Path) -> io::Result<Vec<Entry>> {
    Ok(status::parse(&String::from_utf8_lossy(&git(At::Slot(slot), &STATUS, None)?)))
}

pub fn has_commit(slot: &Path, sha: &str) -> bool {
    git(At::Slot(slot), &["cat-file", "-e", &format!("{sha}^{{commit}}")], None).is_ok()
}

/// Bring the worktree's HEAD commit into the slot, from the worktree itself (a local path).
pub fn fetch_head(slot: &Path, worktree: &Path) -> io::Result<()> {
    git(At::Slot(slot), &["fetch", "-q", "--no-tags", "--no-recurse-submodules", &worktree.to_string_lossy(), "HEAD"], None).map(drop)
}

/// Move the slot to `sha`, dropping any local change and untracked file (ignored files stay).
pub fn checkout(slot: &Path, sha: &str) -> io::Result<()> {
    git(At::Slot(slot), &["checkout", "-q", "-f", "--detach", sha], None)?;
    git(At::Slot(slot), &["clean", "-q", "-ffd"], None).map(drop)
}

/// Git-ignored files and directories of this checkout (not of its submodules), relative to it,
/// without a trailing `/`. A directory whose whole content is ignored is one entry; an ignored
/// repository of its own is not listed.
pub fn ignored(slot: &Path) -> io::Result<Vec<String>> {
    let out = git(At::Slot(slot), &["ls-files", "-z", "--others", "--ignored", "--exclude-standard", "--directory"], None)?;
    Ok(String::from_utf8_lossy(&out).split('\0').filter(|p| !p.is_empty()).map(|p| p.trim_end_matches('/').to_string()).collect())
}

/// `Cargo.toml` files of this slot checkout (not of its submodules), relative to it: tracked, or not
/// yet, like a crate just added or moved. One deleted without a commit is still tracked and listed.
pub fn cargo_manifests(slot: &Path) -> io::Result<Vec<String>> {
    let out = git(At::Slot(slot), &["ls-files", "-z", "--cached", "--others", "--exclude-standard", "--", ":(glob)**/Cargo.toml"], None)?;
    Ok(String::from_utf8_lossy(&out).split('\0').filter(|p| !p.is_empty()).map(String::from).collect())
}

/// Directories of the tracked package manifests (`Package.swift`, `Cargo.toml`) of the caller's
/// checkout and its initialised submodules, relative to it; the root is "" when it has one.
pub fn manifest_dirs(dir: &Path) -> io::Result<Vec<String>> {
    let out =
        git(At::Caller(dir), &["ls-files", "-z", "--recurse-submodules", "--", ":(glob)**/Package.swift", ":(glob)**/Cargo.toml"], None)?;
    let mut dirs: Vec<String> = String::from_utf8_lossy(&out)
        .split('\0')
        .filter(|p| !p.is_empty())
        .map(|p| p.rsplit_once('/').map_or("", |(d, _)| d).to_string())
        .collect();
    dirs.dedup();
    Ok(dirs)
}

/// The mode and path of each file and submodule of the commit the slot is at, from its index.
pub fn index(slot: &Path) -> io::Result<Vec<(String, String)>> {
    let out = git(At::Slot(slot), &["ls-files", "-s", "-z"], None)?;
    let entry = |e: &str| e.split_once('\t').and_then(|(m, path)| Some((m.split(' ').next()?.to_string(), path.to_string())));
    Ok(String::from_utf8_lossy(&out).split('\0').filter_map(entry).collect())
}

/// Directories of this slot checkout that hold no file git tracks or would add: empty, or only
/// ignored files. The outermost one of each.
pub fn bare_dirs(slot: &Path) -> io::Result<Vec<String>> {
    let out = git(At::Slot(slot), &["ls-files", "-z", "--others", "--directory", "--exclude-standard"], None)?;
    Ok(String::from_utf8_lossy(&out).split('\0').filter_map(|p| p.strip_suffix('/')).map(String::from).collect())
}

/// Put these tracked paths back to their HEAD content.
pub fn restore(slot: &Path, paths: &[String]) -> io::Result<()> {
    if paths.is_empty() {
        return Ok(());
    }
    let list = paths.join("\0");
    git(At::Slot(slot), &["checkout", "-q", "HEAD", "--pathspec-from-file=-", "--pathspec-file-nul"], Some(list.as_bytes())).map(drop)
}

/// Paths of submodules (gitlinks) recorded in the index.
pub fn gitlinks(dir: &Path) -> io::Result<Vec<String>> {
    let out = git(At::Caller(dir), &["ls-files", "-s", "-z"], None)?;
    Ok(String::from_utf8_lossy(&out)
        .split('\0')
        .filter(|e| e.starts_with("160000 "))
        .filter_map(|e| e.split_once('\t').map(|(_, p)| p.to_string()))
        .collect())
}

/// True when git tracks at least one file in the caller's `dir` or below it: `dir` is part of what
/// the repository holds, not an untracked directory that only sits inside it (a project kept out
/// of git under a home directory that is a repository of dotfiles).
pub fn tracks_any(dir: &Path) -> bool {
    git(At::Caller(dir), &["ls-files", "--error-unmatch", "--", "."], None).is_ok()
}

/// True when the repository at `worktree` ignores `rel` (a path relative to it), directly or
/// through an ignored parent directory: such a path never reaches the slot unless declared.
pub fn ignores(worktree: &Path, rel: &str) -> bool {
    git(At::Caller(worktree), &["check-ignore", "-q", "--", rel], None).is_ok()
}

/// True when the caller's `dir` is the root of its own checkout (an initialised submodule), not a plain directory.
pub fn is_own_checkout(dir: &Path) -> bool {
    dir.join(".git").exists() && toplevel(dir).ok() == dir.canonicalize().ok()
}

/// A slot clone: objects from a local repository, no checkout, no network.
pub fn clone_local(from_git_dir: &Path, to: &Path) -> io::Result<()> {
    let parent = to.parent().unwrap_or(Path::new("/"));
    std::fs::create_dir_all(parent)?;
    git(At::Outside(parent), &["clone", "-q", "--no-checkout", &from_git_dir.to_string_lossy(), &to.to_string_lossy()], None).map(drop)
}
