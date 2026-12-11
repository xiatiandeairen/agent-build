//! One build at a time per slot. The lock is a flock on a file: the kernel releases it when the
//! last process holding the file open exits. Every process agent-build starts inherits the file (the
//! git commands of the sync as well as xcodebuild), so a killed agent-build (even kill -9) keeps the
//! slot locked until what it started has exited too. Holding the lock therefore means nothing else
//! works in the slot, and a lock file git left there is stale (`sync`).
use crate::{ffi, signals};
use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::fd::AsRawFd;
use std::path::Path;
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
        loop {
            if ffi::try_lock_exclusive(file.as_raw_fd())? {
                fs::write(owner, me)?;
                ffi::set_inheritable(file.as_raw_fd())?;
                return Ok(SlotLock { _file: file });
            }
            if !told {
                let holder = fs::read_to_string(owner).unwrap_or_default(); // empty if it has not written yet
                on_wait(holder.trim());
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

fn open(lock: &Path) -> io::Result<File> {
    if let Some(dir) = lock.parent() {
        fs::create_dir_all(dir)?;
    }
    OpenOptions::new().create(true).truncate(false).read(true).write(true).open(lock)
}
