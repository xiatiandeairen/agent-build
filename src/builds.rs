//! `agb builds` lists the builds that hold a slot now (`--json`: one object per line). It reads the
//! locks and owner records without taking a lock or measuring a slot, so it can be asked often.
use agent_build_core::args::USAGE;
use agent_build_core::builds::{self, Build};
use agent_build_core::{config, slot, slots};
use agent_build_sys::lock;
use std::path::Path;
use std::process::ExitCode;
use std::time::{Duration, SystemTime};
use std::{env, fs, io};

pub fn run(args: &[String]) -> ExitCode {
    let Some(dirs) = config::dirs(|k| env::var(k).ok()) else {
        eprintln!("agb: HOME is not set");
        return ExitCode::from(64);
    };
    let write = match args {
        [] => builds::lines,
        [flag] if flag == "--json" => builds::json_lines,
        _ => {
            eprintln!("agb: {USAGE}");
            return ExitCode::from(64);
        }
    };
    let held = slot::held_dir(&dirs.state, "");
    match running(&held) {
        Ok(found) => {
            write(found).iter().for_each(|line| println!("{line}"));
            ExitCode::SUCCESS
        }
        // No output means no builds, so a program must be able to tell this apart.
        Err(e) => {
            eprintln!("agb: cannot read {}: {e}", held.display());
            ExitCode::from(1)
        }
    }
}

/// None when no build was ever run.
fn running(held: &Path) -> io::Result<Vec<Build>> {
    let dirs = match fs::read_dir(held) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        dirs => dirs?,
    };
    let mut found = Vec::new();
    for dir in dirs {
        let dir = dir?;
        if !dir.path().is_dir() {
            continue; // a stray file, not a slot's records
        }
        let (lock, owner) = (dir.path().join("lock"), dir.path().join("owner"));
        let Some(mut waiting) = lock::waiters(&lock)? else { continue };
        // A build writes who it is just after it takes the lock, and a removal says so just after:
        // until then the record is the last build's.
        if !builds::owner_pid(&fs::read_to_string(&owner).unwrap_or_default()).is_some_and(lock::runs) {
            std::thread::sleep(Duration::from_millis(50));
            let Some(now) = lock::waiters(&lock)? else { continue };
            waiting = now;
        }
        found.push(build(dir.file_name().to_string_lossy().into_owned(), &owner, waiting));
    }
    Ok(found)
}

fn build(name: String, owner: &Path, waiting: usize) -> Build {
    let record = fs::read_to_string(owner).unwrap_or_default();
    let since = fs::metadata(owner).and_then(|m| m.modified()).ok();
    let secs = since.map(|t| SystemTime::now().duration_since(t).unwrap_or_default().as_secs());
    Build { name, worktree: slots::owner_worktree(&record).map(String::from), secs, waiting }
}
