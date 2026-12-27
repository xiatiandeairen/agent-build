//! Steps 1–4 of a run: parse the arguments, find the worktree and its slot, take the slot's lock,
//! and sync the slot to the worktree. Step 5 and 6 (build, report) are in `build`. An invocation
//! that does not build in the slot skips all of it and runs as is.
use crate::{build, cargo};
use agent_build_core::config::{self, Config};
use agent_build_core::report::{self, Outcome};
use agent_build_core::route::{self, Request, SlotBuild, Tool};
use agent_build_core::{args, cargo as cargo_args, container, project, refusal, slot, switch};
use agent_build_sys::lock::{LockError, SlotLock};
use agent_build_sys::{git, ignored, run as process, signals, sync};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::Instant;
use std::{env, fs, io};

pub struct Context {
    pub worktree: PathBuf,
    /// The caller's directory relative to the worktree root, so xcodebuild runs in the same place in the slot.
    pub prefix: String,
    pub config: Config,
    pub slot_name: String,
    pub paths: slot::SlotPaths,
    /// What this run hands to its caller, in the worktree.
    pub output: project::Output,
    /// The project file (`.agents/agb/config.yaml`): the git-ignored paths its build needs
    /// (precondition P8) and those its build makes that a switch keeps.
    pub project: project::Project,
    /// Who this worktree is to the slot's records (`switch::identity`).
    pub me: String,
}

pub fn run(argv: &[String]) -> Outcome {
    let request = match route::request(argv) {
        Ok(Request::Slot(r)) => r,
        Ok(Request::AsIs(tool, rest)) => return as_is(tool, &rest),
        Err(m) => return usage(&m),
    };
    let (ctx, request) = match prepare(request) {
        Ok(c) => c,
        Err(o) => return o,
    };
    signals::install();
    for dir in [Some(ctx.paths.root.as_path()), ctx.paths.lock.parent()].into_iter().flatten() {
        if let Err(e) = fs::create_dir_all(dir) {
            eprintln!("agb: cannot create the slot {}: {e}", dir.display());
            return Outcome::SyncFailed;
        }
    }
    let me = format!("pid {}, worktree {}", std::process::id(), ctx.worktree.display());
    let lock = match SlotLock::acquire(&ctx.paths.lock, &ctx.paths.owner, &me, |holder| eprintln!("{}", report::waiting_line(holder))) {
        Ok(l) => l,
        Err(LockError::Interrupted(sig)) => return Outcome::Signaled(sig),
        Err(LockError::Io(e)) => {
            eprintln!("agb: cannot lock the slot: {e}");
            return Outcome::SyncFailed;
        }
    };
    if let Some(refused) = build::refuse(&ctx, &request) {
        return refused;
    }
    let started = Instant::now();
    if let Err(e) = sync_slot(&ctx) {
        if let Some(sig) = signals::pending() {
            return Outcome::Signaled(sig); // the sync stopped because of the signal
        }
        eprintln!("agb: sync failed, nothing was built: {e}");
        return Outcome::SyncFailed;
    }
    if let Some(sig) = signals::pending() {
        return Outcome::Signaled(sig);
    }
    let sync_secs = started.elapsed().as_secs_f64();
    match &request {
        SlotBuild::Xcodebuild(inv) => build::run(&ctx, inv, &lock, sync_secs),
        SlotBuild::Cargo(inv) => cargo::run(ctx, inv, &lock, sync_secs),
    }
}

/// The program to run for `tool`; tests put a stand-in in its place.
pub fn program(tool: Tool) -> String {
    let var = match tool {
        Tool::Xcodebuild => "AGENT_BUILD_XCODEBUILD",
        Tool::Cargo => "AGENT_BUILD_CARGO",
    };
    env::var(var).unwrap_or_else(|_| tool.name().to_string())
}

/// Hands over to the tool, unchanged, in the caller's directory: no slot, no lock, no sync.
fn as_is(tool: Tool, args: &[String]) -> Outcome {
    eprintln!("{}", report::as_is_line(tool.name(), args));
    let program = program(tool);
    let e = process::exec(&program, args);
    eprintln!("agb: cannot run {program}: {e}");
    // As a shell reports it: not found, or found but not runnable.
    Outcome::Built(if e.kind() == io::ErrorKind::NotFound { 127 } else { 126 })
}

/// Step 4. Who the slot was synced for is removed before anything changes and written back only
/// after the sync completes, so a sync cut short makes the next run clear the slot, whoever runs it.
/// A slot that still cannot be synced is made again once: the slot is a cache, so damage
/// sync does not repair itself (a corrupt index, a read-only directory, ...) costs one cold build
/// instead of failing every run. A failure on the worktree's side fails the second time too.
fn sync_slot(ctx: &Context) -> io::Result<()> {
    let last = fs::read_to_string(&ctx.paths.synced_for).ok();
    let clear = switch::switched(last.as_deref(), &ctx.me);
    if clear {
        sync::remove(&ctx.paths.synced_for)?;
    }
    let not_cleared = ctx.project.not_cleared();
    let declared = clear.then_some(not_cleared.as_slice());
    let synced = match sync::sync(&ctx.worktree, &ctx.paths.source, declared, &ctx.project.keep_generated) {
        Ok(synced) => synced,
        Err(e) => {
            if signals::pending().is_some() {
                return Err(e);
            }
            eprintln!("{}", report::slot_remade_line(&e.to_string()));
            sync::remove(&ctx.paths.source)?;
            sync::sync(&ctx.worktree, &ctx.paths.source, declared, &ctx.project.keep_generated)?
        }
    };
    ignored::sync(&ctx.worktree, &ctx.paths.source, &ctx.project.ignored_inputs, &ctx.paths.ignored_record)?;
    if let Some(previous) = last.as_deref().filter(|_| clear).and_then(|l| l.lines().next()) {
        let kept: Vec<String> = ctx.project.keep_generated.iter().filter(|p| ctx.paths.source.join(p).exists()).cloned().collect();
        if let Some(line) = report::kept_line(&kept, previous) {
            eprintln!("{line}");
        }
    }
    // With no record, an earlier run may have been cut short after it cleared and before this
    // step: what it removed is not there to remove again, so rerun them anyway. A new slot has no
    // `target/` yet, so that costs nothing.
    if synced.lost_build_outputs || last.is_none() {
        sync::rerun_build_scripts(&ctx.worktree, &ctx.paths.source)?;
    }
    fs::write(&ctx.paths.synced_for, &ctx.me)
}

fn usage(message: &str) -> Outcome {
    eprintln!("agb: {message}");
    Outcome::Usage
}

/// The worktree around `cwd` and the name of the slot a build started there uses; the error says why
/// there is none. `agb slots for` answers from here too, so it never names another slot than a build uses.
pub fn place(cwd: &Path, tool: Tool) -> Result<(PathBuf, String), String> {
    let worktree = git::toplevel(cwd).map_err(|_| refusal::not_in_repository_line(cwd, tool.name()))?;
    // The repository found from here may only enclose this directory without tracking it; building
    // then would take that whole repository for the project (a home directory kept in git). A
    // repository whose own root tracks nothing yet is the project itself, not one enclosing it.
    let at_root = cwd.canonicalize().ok().as_deref() == Some(worktree.as_path());
    if !at_root && !git::tracks_any(cwd) {
        return Err(format!(
            "git does not track any file in {} (the repository at {} only encloses it); run agb in a directory git tracks, or `git add` this one",
            cwd.display(),
            worktree.display()
        ));
    }
    git::head(&worktree).map_err(|_| refusal::no_commit_line(&worktree, tool.name()))?;
    let common = git::common_dir(&worktree).map_err(|e| e.to_string())?;
    let name = slot::slot_name(git::origin(&worktree).as_deref(), &common.to_string_lossy());
    Ok((worktree, name))
}

fn prepare(mut request: SlotBuild) -> Result<(Context, SlotBuild), Outcome> {
    let dropped = match &request {
        SlotBuild::Xcodebuild(inv) => &inv.dropped,
        SlotBuild::Cargo(inv) => &inv.dropped,
    };
    for d in dropped {
        eprintln!("{}", report::dropped_line(d));
    }
    let cwd = env::current_dir().map_err(|e| usage(&format!("cannot read the current directory: {e}")))?;
    let (worktree, slot_name) = place(&cwd, request.tool()).map_err(|m| usage(&m))?;
    let prefix = git::prefix(&cwd).unwrap_or_default();
    let mut dirs = config::dirs(|k| env::var(k).ok()).ok_or_else(|| usage("HOME is not set"))?;
    dirs.cache = slot::as_xcode_prints(&dirs.cache);
    let config = load_yaml(&dirs.config.join("config.yaml"), config::parse)?.unwrap_or_default();
    let project = load_yaml(&worktree.join(project::FILE), project::parse)?.unwrap_or_default();
    let mut paths = slot::slot_paths(&dirs.cache, &dirs.state, &slot_name);
    let output = project::output(&worktree);
    if let Some(message) = unsynced_project(&request, &cwd, &worktree, &project.ignored_inputs) {
        return Err(usage(&message));
    }
    let to_slot = |p: &str| in_slot(p, &cwd, &worktree, &output.dir, &paths.source);
    let moved = match &mut request {
        SlotBuild::Xcodebuild(inv) => {
            args::anchor_test_products(&mut inv.args, &cwd);
            args::relocate(&mut inv.args, to_slot)
        }
        SlotBuild::Cargo(inv) => cargo_args::relocate(&mut inv.args, to_slot),
    };
    if let SlotBuild::Xcodebuild(inv) = &request {
        paths = paths.clone().for_container(&container::key(&inv.args, &prefix, &paths.source.to_string_lossy()));
    }
    for (flag, from, to) in moved {
        if Path::new(&to).starts_with(&paths.source) {
            eprintln!("{}", report::relocated_line(&flag, &from, &to));
        }
    }
    let git_inode = fs::symlink_metadata(worktree.join(".git"))
        .map_err(|e| usage(&format!("cannot read {}: {e}", worktree.join(".git").display())))?
        .ino();
    let me = switch::identity(&worktree.to_string_lossy(), git_inode);
    Ok((Context { worktree, prefix, config, slot_name, paths, output, project, me }, request))
}

/// A project the arguments name (`--manifest-path`, `-project`, `-workspace`) that git ignores and
/// `ignored_inputs` does not list: sync never carries it, so the tool would fail in the slot saying
/// the file does not exist. Named as narrowly as the flag says: the manifest's directory, the
/// project or workspace itself.
fn unsynced_project(request: &SlotBuild, cwd: &Path, worktree: &Path, declared: &[String]) -> Option<String> {
    let record = std::cell::RefCell::new(Vec::<(String, String)>::new());
    match request {
        SlotBuild::Cargo(inv) => {
            cargo_args::relocate(&mut inv.args.clone(), |v| {
                record.borrow_mut().push(("--manifest-path".into(), v.to_string()));
                None
            });
        }
        SlotBuild::Xcodebuild(inv) => {
            let a = &inv.args;
            for i in 1..a.len() {
                if a[i - 1] == "-project" || a[i - 1] == "-workspace" {
                    record.borrow_mut().push((a[i - 1].clone(), a[i].clone()));
                }
            }
        }
    }
    let root = worktree.canonicalize().ok()?;
    for (flag, value) in record.into_inner() {
        let path = cwd.join(&value);
        let unit = if flag == "--manifest-path" { path.parent()?.to_path_buf() } else { path };
        let Ok(real) = unit.canonicalize() else { continue };
        let Ok(rel) = real.strip_prefix(&root) else { continue };
        let rel = rel.to_string_lossy().into_owned();
        if rel.is_empty() || declared.iter().any(|d| Path::new(&rel).starts_with(d)) || !git::ignores(worktree, &rel) {
            continue;
        }
        return Some(format!(
            "git ignores {rel} ({flag} {value}), so it never reaches the slot; run agb inside that project's own repository, or list it in {}:\nignored_inputs:\n  - {rel}",
            project::FILE
        ));
    }
    None
}

/// Where xcodebuild, running in the slot, finds `value`. A path inside the worktree, however it is
/// spelled (through a symbolic link, or not created yet), becomes the slot's copy. A path into the
/// worktree's output stays there, as an absolute path: the slot has no copy of it (an `.xctestrun`
/// from an earlier `build-for-testing`, say). Other relative paths need nothing: xcodebuild runs in
/// the same directory of the slot.
fn in_slot(value: &str, cwd: &Path, worktree: &Path, output: &Path, slot_src: &Path) -> Option<String> {
    let path = cwd.join(value);
    let real = path.canonicalize().ok().or_else(|| Some(path.parent()?.canonicalize().ok()?.join(path.file_name()?)))?;
    if real.starts_with(output) {
        return Path::new(value).is_relative().then(|| real.to_string_lossy().into_owned());
    }
    if Path::new(value).is_relative() {
        return None;
    }
    let rest = real.strip_prefix(worktree).ok()?;
    Some(slot_src.join(rest).to_string_lossy().into_owned())
}

/// An optional YAML file: `None` when it does not exist; a parse error names the file and line.
fn load_yaml<T>(path: &Path, parse: impl Fn(&str) -> Result<T, config::ConfigError>) -> Result<Option<T>, Outcome> {
    match fs::read_to_string(path) {
        Ok(text) => parse(&text).map(Some).map_err(|e| usage(&format!("{}: {e}", path.display()))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(usage(&format!("cannot read {}: {e}", path.display()))),
    }
}
