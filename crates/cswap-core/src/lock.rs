//! Locks shared with Claude Code and with the Python claude-swap.
//!
//! Claude Code guards its token refresh and its `.claude.json` writes with the
//! npm `proper-lockfile` protocol (read from the Claude Code 2.1.218 bundle by
//! the Python project, `claude_locks.py`):
//!
//! - The lock is a directory; `mkdir` succeeding is the mutex.
//! - The refresh takes `<config-home>/.oauth_refresh.lock`, then the legacy
//!   `<config-home>.lock`. Both are stale only after 60 s, and live holders
//!   touch them every 5 s.
//! - The config lock, `.claude.json.lock`, is stale after 10 s.
//!
//! A stale lock is removed under a sibling `.takeover` directory, re-checking
//! staleness inside it, so two waiters can't both remove it.
//!
//! claude-swap's own lock is `<backup root>/.lock`, held with `flock` on Unix
//! and `LockFileEx` on Windows. The Python tool locks byte 0 of the same file
//! with `msvcrt.locking`; a whole-file `LockFileEx` overlaps that byte, so the
//! two exclude each other.
//!
//! Order is always: claude-swap's lock, Claude Code's credential locks, its
//! config lock. Never the other way round.

use crate::error::{Error, IoContext, Result};
use filetime::FileTime;
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant, SystemTime},
};

pub const CREDENTIALS_STALE: Duration = Duration::from_secs(60);
pub const CONFIG_STALE: Duration = Duration::from_secs(10);
const TOUCH_EVERY: Duration = Duration::from_secs(3);
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(9);
const DECLINE_BACKOFF: Duration = Duration::from_millis(50);
const TAKEOVER_STALE: Duration = Duration::from_secs(5);

/// A `proper-lockfile` compatible lock. Released, and its heartbeat stopped,
/// when dropped.
pub struct DirLock {
    path: PathBuf,
    stop: Arc<AtomicBool>,
    toucher: Option<JoinHandle<()>>,
}

fn age(path: &Path) -> Option<Duration> {
    let modified = fs::metadata(path).ok()?.modified().ok()?;
    Some(SystemTime::now().duration_since(modified).unwrap_or_default())
}

fn nap(want: Duration, start: Instant, timeout: Duration) {
    let left = timeout.saturating_sub(start.elapsed());
    thread::sleep(want.min(left));
}

fn remove_if_still_stale(lock: &Path, stale: Duration) -> bool {
    let mut name = lock.file_name().unwrap_or_default().to_os_string();
    name.push(".takeover");
    let takeover = lock.with_file_name(name);
    if fs::create_dir(&takeover).is_err() {
        if age(&takeover).is_some_and(|a| a > TAKEOVER_STALE) {
            let _ = fs::remove_dir(&takeover).or_else(|_| fs::remove_file(&takeover));
        }
        return false;
    }
    let removed = age(lock).is_some_and(|a| a > stale) && fs::remove_dir(lock).is_ok();
    let _ = fs::remove_dir(&takeover);
    removed
}

impl DirLock {
    pub fn acquire(path: PathBuf, stale: Duration, timeout: Duration) -> Result<Self> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).ctx(|| format!("could not create {}", parent.display()))?;
        }
        let start = Instant::now();
        loop {
            match fs::create_dir(&path) {
                Ok(()) => break,
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e).ctx(|| format!("could not create {}", path.display())),
            }
            if start.elapsed() > timeout {
                return Err(Error::LockTimeout(
                    path.file_name().unwrap_or_default().to_string_lossy().into_owned(),
                ));
            }
            match age(&path) {
                // A dangling symlink: mkdir says it exists, stat says it doesn't.
                None => nap(DECLINE_BACKOFF, start, timeout),
                Some(a) if a > stale => {
                    if !remove_if_still_stale(&path, stale) {
                        nap(DECLINE_BACKOFF, start, timeout);
                    }
                }
                Some(_) => nap(
                    Duration::from_millis(250 + fastrand::u64(0..250)),
                    start,
                    timeout,
                ),
            }
        }

        let stop = Arc::new(AtomicBool::new(false));
        let (p, s) = (path.clone(), stop.clone());
        let toucher = thread::spawn(move || loop {
            thread::park_timeout(TOUCH_EVERY);
            if s.load(Ordering::Acquire) {
                break;
            }
            #[allow(deprecated)]
            let _ = filetime::set_file_mtime(&p, FileTime::now());
        });
        Ok(Self {
            path,
            stop,
            toucher: Some(toucher),
        })
    }
}

impl Drop for DirLock {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(handle) = self.toucher.take() {
            handle.thread().unpark();
            let _ = handle.join();
        }
        let _ = fs::remove_dir(&self.path);
    }
}

/// Claude Code's two credential locks, primary first.
pub struct CredentialsLock {
    _primary: DirLock,
    _legacy: DirLock,
}

impl CredentialsLock {
    pub fn acquire(paths: &crate::paths::Paths) -> Result<Self> {
        let primary = DirLock::acquire(paths.oauth_refresh_lock(), CREDENTIALS_STALE, DEFAULT_TIMEOUT)?;
        let legacy = DirLock::acquire(paths.legacy_credentials_lock(), CREDENTIALS_STALE, DEFAULT_TIMEOUT)?;
        Ok(Self {
            _primary: primary,
            _legacy: legacy,
        })
    }
}

/// An exclusive lock on a plain file, shared with the Python tool's `FileLock`.
pub struct FileLock {
    file: fs::File,
}

impl FileLock {
    pub fn acquire(path: &Path, timeout: Duration) -> Result<Self> {
        use fs4::fs_std::FileExt;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).ctx(|| format!("could not create {}", parent.display()))?;
        }
        let file = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(path)
            .ctx(|| format!("could not open {}", path.display()))?;
        let start = Instant::now();
        loop {
            match file.try_lock_exclusive() {
                Ok(true) => return Ok(Self { file }),
                Ok(false) => {}
                Err(e) => return Err(e).ctx(|| format!("could not lock {}", path.display())),
            }
            if start.elapsed() > timeout {
                return Err(Error::LockTimeout(
                    path.file_name().unwrap_or_default().to_string_lossy().into_owned(),
                ));
            }
            nap(Duration::from_millis(100), start, timeout);
        }
    }
}

impl Drop for FileLock {
    fn drop(&mut self) {
        use fs4::fs_std::FileExt;
        let _ = FileExt::unlock(&self.file);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dir_lock_is_exclusive_and_released() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.lock");
        let held = DirLock::acquire(path.clone(), CONFIG_STALE, DEFAULT_TIMEOUT).unwrap();
        assert!(path.is_dir());
        let second = DirLock::acquire(path.clone(), CONFIG_STALE, Duration::from_millis(300));
        assert!(matches!(second, Err(Error::LockTimeout(_))));
        drop(held);
        assert!(!path.exists());
        DirLock::acquire(path, CONFIG_STALE, DEFAULT_TIMEOUT).unwrap();
    }

    #[test]
    fn stale_dir_lock_is_taken_over() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.lock");
        fs::create_dir(&path).unwrap();
        let old = FileTime::from_system_time(SystemTime::now() - Duration::from_secs(120));
        #[allow(deprecated)]
        filetime::set_file_mtime(&path, old).unwrap();
        DirLock::acquire(path, CONFIG_STALE, Duration::from_secs(2)).unwrap();
    }

    #[test]
    fn file_lock_is_exclusive() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(".lock");
        let held = FileLock::acquire(&path, DEFAULT_TIMEOUT).unwrap();
        assert!(FileLock::acquire(&path, Duration::from_millis(250)).is_err());
        drop(held);
        FileLock::acquire(&path, DEFAULT_TIMEOUT).unwrap();
    }
}
