//! `agb slots` lists every project's slot (`--json`: one object per line); `agb slots remove <slot>...` deletes slots, each one
//! only while holding its lock, so a build that is using it is never pulled out from under it.
//! `agb slots for <command>` names the slot a command would build in, for a program that queues builds.
use crate::app;
use agent_build_core::args::USAGE;
use agent_build_core::route::{self, Request};
use agent_build_core::slots::{self, Entry};
use agent_build_core::{config, slot};
use agent_build_sys::cache;
use agent_build_sys::lock::{self, SlotLock};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::SystemTime;
use std::{env, fs, io};

pub fn run(args: &[String]) -> ExitCode {
    if args.first().is_some_and(|a| a == "for") {
        return name_for(&args[1..]);
    }
    let Some(dirs) = config::dirs(|k| env::var(k).ok()) else {
        eprintln!("agb: HOME is not set");
        return ExitCode::from(64);
    };
    let slots_dir = slot::as_xcode_prints(&dirs.cache).join("slots");
    match args.split_first() {
        None => print(&slots::lines(entries(&slots_dir, &dirs.state).unwrap_or_default(), &slots_dir.to_string_lossy())),
        Some((flag, [])) if flag == "--json" => match entries(&slots_dir, &dirs.state) {
            Ok(entries) => print(&slots::json_lines(entries)),
            // No output means no slots, so a program must be able to tell this apart.
            Err(e) => {
                eprintln!("agb: cannot read {}: {e}", slots_dir.display());
                ExitCode::from(1)
            }
        },
        Some((cmd, names)) if cmd == "remove" && !names.is_empty() => remove(&slots_dir, &dirs.state, names),
        _ => {
            eprintln!("agb: {USAGE}");
            ExitCode::from(64)
        }
    }
}

/// Prints the name of the slot this command would build in here, or nothing when it runs without one.
/// Builds nothing and takes no lock, so it answers while a build runs.
fn name_for(command: &[String]) -> ExitCode {
    let name = route::request(command).and_then(|request| match request {
        Request::AsIs(..) => Ok(None),
        Request::Slot(build) => {
            let cwd = env::current_dir().map_err(|e| format!("cannot read the current directory: {e}"))?;
            app::place(&cwd, build.tool()).map(|(_, name)| Some(name))
        }
    });
    match name {
        Ok(name) => print(&Vec::from_iter(name)),
        Err(message) => {
            eprintln!("agb: {message}");
            ExitCode::from(64)
        }
    }
}

fn print(lines: &[String]) -> ExitCode {
    for line in lines {
        println!("{line}");
    }
    ExitCode::SUCCESS
}

/// Every slot; none when the directory does not exist yet.
fn entries(slots_dir: &Path, state: &Path) -> io::Result<Vec<Entry>> {
    let names: Vec<String> = match fs::read_dir(slots_dir) {
        Ok(rd) => rd.filter_map(Result::ok).filter(|e| e.path().is_dir()).map(|e| e.file_name().to_string_lossy().into_owned()).collect(),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(e),
    };
    Ok(names.into_iter().map(|name| entry(slots_dir, state, name)).collect())
}

fn entry(slots_dir: &Path, state: &Path, name: String) -> Entry {
    let root = slots_dir.join(&name);
    // Slots made before the lock moved out of them keep their owner record inside.
    let owner = [slot::held_dir(state, &name).join("owner"), root.join("owner")].into_iter().find(|p| p.exists());
    let record = owner.as_ref().and_then(|p| fs::read_to_string(p).ok()).unwrap_or_default();
    let worktree = slots::owner_worktree(&record).map(String::from);
    let worktree_exists = worktree.as_deref().is_some_and(|w| Path::new(w).exists());
    let idle_secs = owner
        .and_then(|p| fs::metadata(p).and_then(|m| m.modified()).ok())
        .and_then(|t| SystemTime::now().duration_since(t).ok())
        .map(|d| d.as_secs());
    Entry { bytes: cache::disk_usage(&root), name, idle_secs, worktree, worktree_exists }
}

fn remove(slots_dir: &Path, state: &Path, names: &[String]) -> ExitCode {
    let mut ok = true;
    for name in names {
        let root = slots_dir.join(name);
        if !slots::removable_name(name) || !root.is_dir() {
            eprintln!("agb: no slot named `{name}` in {}; `agb slots` lists them", slots_dir.display());
            ok = false;
            continue;
        }
        ok &= remove_one(&root, &slot::held_dir(state, name), name);
    }
    if ok { ExitCode::SUCCESS } else { ExitCode::from(1) }
}

fn remove_one(root: &Path, held: &Path, name: &str) -> bool {
    let lock: PathBuf = held.join("lock");
    let guard = match SlotLock::try_acquire(&lock) {
        Ok(Some(g)) => g,
        Ok(None) => {
            let holder = fs::read_to_string(held.join("owner")).unwrap_or_default();
            eprintln!("agb: `{name}` is in use ({}); not removed", holder.trim());
            return false;
        }
        Err(e) => {
            eprintln!("agb: cannot lock `{name}`: {e}; not removed");
            return false;
        }
    };
    let removing = lock::mark_removing(&lock).ok(); // for `agb builds`; it does not stop the removal
    let bytes = cache::disk_usage(root);
    // The lock file stays: a build already waiting on it must keep excluding the next one.
    let removed = fs::remove_dir_all(root);
    drop(removing); // first: a build that takes the lock next must be seen
    drop(guard);
    match removed {
        Ok(()) => {
            println!("agb: removed `{name}` ({})", slots::size(bytes));
            true
        }
        Err(e) => {
            eprintln!("agb: cannot remove `{name}`: {e}");
            false
        }
    }
}
