//! One build at a time per slot. The lock is a flock on a file: the kernel releases it when the
//! last process holding the file open exits. Every process agent-build starts inherits the file (the
//! git commands of the sync as well as xcodebuild), so a killed agent-build (even kill -9) keeps the
//! slot locked until what it started has exited too. Holding the lock therefore means nothing else
//! works in the slot, and a lock file git left there is stale (`sync`).
use crate::{ffi, signals};
use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub struct SlotLock {
    /// Held open for the run: closing it is what releases the slot.
    _file: File,
}

#[derive(Debug)]
pub enum LockError {
    Io(io::Error),
    Interrupted(i32),
}

impl From<io::Error> for LockError {
    fn from(e: io::Error) -> Self {
        LockError::Io(e)
    }
}

impl SlotLock {
    /// Blocks until the slot is free. `on_wait` is called once, with who holds it, if we have to wait.
    pub fn acquire(lock: &Path, owner: &Path, me: &str, mut on_wait: impl FnMut(&str)) -> Result<SlotLock, LockError> {
        let file = open(lock)?;
        let mut told = false;
        let mut waiting = None; // held while this waits
        loop {
            if ffi::try_lock_exclusive(file.as_raw_fd())? {
                drop(waiting); // it builds now
                fs::write(owner, me)?;
                ffi::set_inheritable(file.as_raw_fd())?;
                return Ok(SlotLock { _file: file });
            }
            if !told {
                let holder = fs::read_to_string(owner).unwrap_or_default(); // empty if it has not written yet
                on_wait(holder.trim());
                // Only `agb builds` counts it: a build must not fail over it.
                waiting = mark(lock, i64::from(std::process::id())).ok();
                told = true;
            }
            if let Some(sig) = signals::pending() {
                return Err(LockError::Interrupted(sig));
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    /// The slot's lock if no build holds it, without waiting and without claiming to be its
    /// owner (`agb slots remove` holds it only while it deletes the slot). Not inherited.
    pub fn try_acquire(lock: &Path) -> io::Result<Option<SlotLock>> {
        let file = open(lock)?;
        Ok(ffi::try_lock_exclusive(file.as_raw_fd())?.then_some(SlotLock { _file: file }))
    }
}

/// The byte of the `waiting` file that is locked while a slot is deleted; no process has id 0.
const REMOVING: i64 = 0;
/// Past every process id.
const BYTES: i64 = 1 << 31;

/// Beside the lock, a file that stays empty: each build that waits locks the byte numbered like its
/// process, so one that is killed is gone from the count at once and leaves nothing to clean up.
fn waiting(lock: &Path) -> PathBuf {
    lock.with_file_name("waiting")
}

fn mark(lock: &Path, byte: i64) -> io::Result<File> {
    let file = open(&waiting(lock))?;
    ffi::lock_byte(file.as_raw_fd(), byte)?;
    Ok(file)
}

/// Says that whoever holds this slot's lock deletes the slot and does not build, until dropped.
pub fn mark_removing(lock: &Path) -> io::Result<File> {
    mark(lock, REMOVING)
}

/// How many builds wait for the build that holds `lock`; `None` when no build does. Only looks:
/// taking the lock, even for a moment, would make a build that starts just then wait.
pub fn waiters(lock: &Path) -> io::Result<Option<usize>> {
    let Some(file) = open_existing(lock)? else { return Ok(None) };
    if ffi::find_lock(file.as_raw_fd(), 0, 0)?.is_none() {
        return Ok(None);
    }
    let Some(file) = open_existing(&waiting(lock))? else { return Ok(Some(0)) };
    let fd = file.as_raw_fd();
    if ffi::find_lock(fd, REMOVING, 1)?.is_some() {
        return Ok(None);
    }
    // Each lock found splits its range in two; both sides may hold more.
    let (mut count, mut ranges) = (0, vec![(REMOVING + 1, BYTES)]);
    while let Some((start, end)) = ranges.pop() {
        if start >= end {
            continue; // a length of 0 would mean to the end
        }
        if let Some(at) = ffi::find_lock(fd, start, end - start)? {
            count += 1;
            ranges.extend([(start, at), (at + 1, end)]);
        }
    }
    Ok(Some(count))
}

/// Whether the process that wrote an owner record still runs.
pub fn runs(pid: u32) -> bool {
    ffi::runs(pid)
}

fn open_existing(path: &Path) -> io::Result<Option<File>> {
    match File::open(path) {
        Ok(f) => Ok(Some(f)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn open(lock: &Path) -> io::Result<File> {
    if let Some(dir) = lock.parent() {
        fs::create_dir_all(dir)?;
    }
    OpenOptions::new().create(true).truncate(false).read(true).write(true).open(lock)
}
