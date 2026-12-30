//! What a running copy is doing, for a window that shows it, and how that window pauses or stops it.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Condvar, Mutex};

/// Files from this size on report their bytes in steps of this size while they are copied.
#[cfg_attr(not(any(target_os = "linux", windows)), allow(dead_code))]
pub(crate) const STEP: u64 = 16 << 20;

/// A running copy. Give the same `Live` to [`Options::live`](crate::Options::live) and to whoever
/// shows it: every number can be read at any time. It can be shared by several copies in a row.
#[derive(Debug, Default)]
pub struct Live {
    files: AtomicU64,
    files_total: AtomicU64,
    bytes: AtomicU64,
    bytes_total: AtomicU64,
    // Captured at the source, even if a copy finishes before a polling thread runs.
    #[cfg(test)]
    first_step: AtomicU64,
    /// The totals came from [`Live::expect`], so a copy does not add its own.
    expected: AtomicBool,
    current: Mutex<PathBuf>,
    stopped: AtomicBool,
    paused: AtomicBool,
    waiting: Mutex<()>,
    resumed: Condvar,
}

impl Live {
    /// Set the totals in advance, for several copies that belong together.
    pub fn expect(&self, files: u64, bytes: u64) {
        self.expected.store(true, Relaxed);
        self.files_total.store(files, Relaxed);
        self.bytes_total.store(bytes, Relaxed);
    }

    /// Finished files and all files. The total still grows while the source is being read.
    pub fn files(&self) -> (u64, u64) {
        (self.files.load(Relaxed), self.files_total.load(Relaxed))
    }

    /// Copied bytes and all bytes. Counts the finished part of large files too.
    pub fn bytes(&self) -> (u64, u64) {
        (self.bytes.load(Relaxed), self.bytes_total.load(Relaxed))
    }

    /// The file that was started last. Empty before the first one.
    pub fn current(&self) -> PathBuf {
        self.current.lock().unwrap().clone()
    }

    /// Let the copy wait until [`Live::resume`]. Files in progress wait too, half finished.
    pub fn pause(&self) {
        self.paused.store(true, Relaxed);
    }

    pub fn resume(&self) {
        let _guard = self.waiting.lock().unwrap();
        self.paused.store(false, Relaxed);
        self.resumed.notify_all();
    }

    pub fn is_paused(&self) -> bool {
        self.paused.load(Relaxed)
    }

    /// End the copy early, also a paused one. A half-finished file is removed.
    pub fn stop(&self) {
        let _guard = self.waiting.lock().unwrap();
        self.stopped.store(true, Relaxed);
        self.resumed.notify_all();
    }

    pub fn is_stopped(&self) -> bool {
        self.stopped.load(Relaxed)
    }

    pub(crate) fn found(&self, bytes: u64) {
        if !self.expected.load(Relaxed) {
            self.files_total.fetch_add(1, Relaxed);
            self.bytes_total.fetch_add(bytes, Relaxed);
        }
    }

    pub(crate) fn start(&self, file: &Path) {
        // Another worker showing its own file at this moment is just as good.
        if let Ok(mut current) = self.current.try_lock() {
            current.clear();
            current.push(file);
        }
    }

    pub(crate) fn wait(&self) {
        if self.is_paused() {
            let mut guard = self.waiting.lock().unwrap();
            while self.is_paused() && !self.is_stopped() {
                guard = self.resumed.wait(guard).unwrap();
            }
        }
    }
}

/// Counts the bytes of one file while they move. This is where a copy waits and where it stops.
pub(crate) struct Meter<'a> {
    live: Option<&'a Live>,
    cancel: Option<&'a AtomicBool>,
    counted: AtomicU64,
}

impl<'a> Meter<'a> {
    pub fn new(live: Option<&'a Live>, cancel: Option<&'a AtomicBool>) -> Self {
        Meter { live, cancel, counted: AtomicU64::new(0) }
    }

    /// Whether anybody wants to follow or stop a file while it is copied.
    #[cfg_attr(not(any(target_os = "linux", windows)), allow(dead_code))]
    pub fn follows(&self, size: u64) -> bool {
        size > STEP && (self.live.is_some() || self.cancel.is_some())
    }

    /// `n` more bytes have arrived.
    pub fn step(&self, n: u64) -> io::Result<()> {
        self.counted.fetch_add(n, Relaxed);
        if let Some(live) = self.live {
            live.bytes.fetch_add(n, Relaxed);
            #[cfg(test)]
            if n > 0 {
                let _ = live.first_step.compare_exchange(0, n, Relaxed, Relaxed);
            }
            live.wait();
        }
        if self.live.is_some_and(Live::is_stopped) || self.cancel.is_some_and(|c| c.load(Relaxed)) {
            return Err(crate::cancelled_error());
        }
        Ok(())
    }

    /// An attempt failed: its bytes do not count.
    pub fn undo(&self) {
        self.count(0);
    }

    /// The file is finished, with its size as the source reported it.
    pub fn finish(&self, size: u64) {
        self.count(size);
        if let Some(live) = self.live {
            live.files.fetch_add(1, Relaxed);
        }
    }

    fn count(&self, size: u64) {
        let counted = self.counted.swap(size, Relaxed);
        if let Some(live) = self.live {
            live.bytes.fetch_add(size.wrapping_sub(counted), Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_file_reports_bytes_during_copy() {
        use crate::{copy, CopyStrategy::*, Options};
        use std::{fs, sync::Arc};

        let folder = tempfile::tempdir().unwrap();
        let src = folder.path().join("source");
        let dst = folder.path().join("copy");
        let size = 70_000_000;
        fs::write(&src, vec![7; size]).unwrap();
        for (strategy, verify) in [
            (OsCopy, false),
            (Buffered, false),
            (Buffered, true),
            (Chunked, false),
            (Chunked, true),
        ] {
            let live = Arc::new(Live::default());
            let opts = Options {
                force_strategy: Some(strategy),
                verify,
                allow_clone: false,
                live: Some(live.clone()),
                ..Options::default()
            };
            assert!(copy(&src, &dst, &opts).unwrap().ok());
            let first = live.first_step.load(Relaxed);
            // Windows chooses the callback size. Other platforms without
            // stepped OS copies report their bytes only on completion.
            match strategy {
                OsCopy if cfg!(windows) => assert!((1..=size as u64).contains(&first)),
                OsCopy if !cfg!(target_os = "linux") => {}
                _ => assert!((1..size as u64).contains(&first), "{strategy:?} {verify}: {first}"),
            }
            assert_eq!(live.bytes(), (size as u64, size as u64));
            fs::remove_file(&dst).unwrap();
        }
    }

    #[test]
    fn a_failed_attempt_takes_its_bytes_back() {
        let live = Live::default();
        let meter = Meter::new(Some(&live), None);
        meter.step(30).unwrap();
        meter.step(20).unwrap();
        assert_eq!(live.bytes().0, 50);
        meter.undo();
        assert_eq!(live.bytes().0, 0);
        meter.step(40).unwrap();
        meter.finish(70);
        assert_eq!((live.bytes().0, live.files().0), (70, 1));
    }

    #[test]
    fn a_paused_copy_waits_and_can_be_stopped() {
        let live = Live::default();
        live.pause();
        std::thread::scope(|scope| {
            let waiting = scope.spawn(|| Meter::new(Some(&live), None).step(1).is_err());
            std::thread::sleep(std::time::Duration::from_millis(30));
            assert!(!waiting.is_finished());
            live.stop();
            assert!(waiting.join().unwrap());
        });
    }
}
