//! copywiz-core: a cross-platform copy engine.
//!
//! One call, [`copy`], moves a file or a directory tree. For every file the planner picks the
//! cheapest rung of the "trick ladder" (clone -> OS copy -> buffered -> parallel chunks), falls
//! back down the ladder on failure, optionally verifies with BLAKE3, and the returned [`Summary`]
//! says exactly what was done and what was not preserved.

pub mod medium;
pub mod plan;
#[path = "io.rs"]
mod prim;
mod meta;
mod json;
mod diskorder;
pub mod govern;
mod live;
mod sync;

use live::Meter;
use plan::{choose_strategy, fallback, FileFacts, PlanConfig, Strategy};
use prim::Digest;
use rayon::prelude::*;
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::Instant;

pub use live::Live;
pub use plan::Strategy as CopyStrategy;
pub use sync::{sync, SyncChange, SyncSummary};

/// Progress snapshot handed to the optional progress callback after each file.
#[derive(Debug, Clone, Copy)]
pub struct Progress {
    pub files_done: u64,
    pub files_total: u64,
    pub bytes_done: u64,
    pub bytes_total: u64,
}

pub type ProgressFn = dyn Fn(Progress) + Send + Sync;

#[derive(Clone)]
pub struct Options {
    /// Worker threads; 0 = automatic, chosen from the storage types (see `plan::auto_threads`).
    pub threads: usize,
    /// Hash source and destination with BLAKE3 and compare.
    pub verify: bool,
    /// Try copy-on-write clones when source and destination share a volume.
    pub allow_clone: bool,
    /// Chunk size for parallel copy of big files.
    pub chunk_size: u64,
    /// Files at or above this size may be copied in parallel chunks.
    pub chunk_threshold: u64,
    pub preserve_times: bool,
    pub preserve_permissions: bool,
    /// Unix only; needs root. Failures are counted, not fatal.
    pub preserve_owner: bool,
    /// Experiments / benchmarking: use this strategy for every file (falls back on failure).
    pub force_strategy: Option<Strategy>,
    /// Windows: OS copies of files at or above this size bypass the file cache
    /// (CopyFileExW + COPY_FILE_NO_BUFFERING, like robocopy /J). `u64::MAX` = never.
    pub unbuffered_threshold: u64,
    /// In what order files are handed to the workers (two-pass mode only).
    pub order: Order,
    /// Retries per file for transient errors (access denied, sharing/lock violation, network).
    pub retries: u32,
    /// Tune the number of parallel copies while copying (when `threads` is 0).
    pub adaptive: bool,
    /// Hand files out from one shared in-order queue instead of rayon's split ranges
    /// (two-pass mode). Big files then rely on their own strategy for parallelism.
    pub queue: bool,
    /// Windows: use CopyFile2 (as robocopy does) for OS copies instead of CopyFileExW.
    pub copyfile2: bool,
    /// Windows: extra COPY_FILE_* flags OR'd into every OS copy (experiments).
    pub win_copy_flags: u32,
    /// Windows: extra CreateFile flags when CopyWiz opens sources itself (experiments).
    pub win_src_flags: u32,
    /// Start copying while the tree is still being scanned (folders are created as found).
    /// Hides scan time, e.g. over a network share; files are copied in walk order.
    pub pipeline: bool,
    /// Close written files on this many background threads (0 = close inline). Helps when
    /// closing is slow, e.g. Windows Defender scanning on close. Only for files CopyWiz writes itself.
    pub deferred_close: usize,
    /// Set to true from another thread to stop early.
    pub cancel: Option<Arc<AtomicBool>>,
    pub progress: Option<Arc<ProgressFn>>,
    /// Follow the copy while it runs, also inside large files, and pause or stop it.
    pub live: Option<Arc<Live>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Order {
    /// Biggest first: no giant file starts last and leaves the other threads idle at the end.
    SizeDesc,
    /// Directory walk order: each worker stays inside a few folders (less folder-lock contention).
    Walk,
    /// Files >= chunk_threshold first (biggest first), then the rest in walk order.
    BigThenWalk,
    /// Where the files sit on the source disk (NTFS file ID / inode), front to back: fewer seeks
    /// when reading from a spinning disk.
    Disk,
}

impl Order {
    pub fn parse(s: &str) -> Option<Order> {
        Some(match s {
            "size" => Order::SizeDesc,
            "walk" => Order::Walk,
            "big-then-walk" => Order::BigThenWalk,
            "disk" => Order::Disk,
            _ => return None,
        })
    }
}

impl Options {
    fn cancelled(&self) -> bool {
        self.cancel.as_ref().is_some_and(|c| c.load(Relaxed)) || self.live.as_ref().is_some_and(|l| l.is_stopped())
    }

    /// The scan met a file.
    fn found(&self, file: &FileJob) {
        if let Some(live) = &self.live {
            live.found(file.size);
        }
    }
}

impl Default for Options {
    fn default() -> Self {
        Options {
            threads: 0,
            verify: false,
            allow_clone: true,
            chunk_size: 16 << 20,
            chunk_threshold: 64 << 20,
            preserve_times: true,
            preserve_permissions: true,
            preserve_owner: true,
            force_strategy: None,
            // Only truly huge OS copies bypass the cache. Unbuffered lands data on disk sooner but
            // returns later (dev-4 movie SSD->SSD: 2.23 s + 0.01 s flush vs ~1.9 s + 0.73 s), so it
            // is kept for files big enough to flush everything else out of the cache.
            unbuffered_threshold: 8 << 30,
            order: Order::BigThenWalk,
            deferred_close: 0,
            pipeline: false,
            copyfile2: false,
            win_copy_flags: 0,
            win_src_flags: 0,
            queue: false,
            // Opt-in until it has been benchmarked on every route (see FINDINGS.md).
            adaptive: false,
            retries: 3,
            cancel: None,
            progress: None,
            live: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct FileError {
    pub path: String,
    pub op: &'static str,
    pub message: String,
}

/// What happened, including what was *not* carried over.
#[derive(Debug, Default, Clone)]
pub struct Summary {
    pub files_total: u64,
    pub files_copied: u64,
    pub files_failed: u64,
    /// Retry attempts made for transient errors.
    pub retries: u64,
    pub bytes_copied: u64,
    pub dirs_created: u64,
    pub symlinks_created: u64,
    pub hardlinks_created: u64,
    pub verified_files: u64,
    pub verify_mismatches: u64,
    pub elapsed_secs: f64,
    pub throughput_mb_s: f64,
    pub threads: usize,
    /// Self-tuning trace: (seconds, worker limit, measured rate).
    pub governor: Vec<govern::Step>,
    pub src_medium: Option<medium::Medium>,
    pub dst_medium: Option<medium::Medium>,
    /// How many files each strategy handled.
    pub strategies: BTreeMap<String, u64>,
    /// Counts of things that could not be preserved in this run.
    pub dropped: BTreeMap<String, u64>,
    /// Things this version never preserves.
    pub limitations: Vec<String>,
    /// First 1000 errors.
    pub errors: Vec<FileError>,
    pub errors_total: u64,
    /// Seconds spent in each phase: scan, mkdir, copy, finish (links + folder metadata).
    pub phases: Vec<(&'static str, f64)>,
}

impl Summary {
    /// Every file was copied without an error. False as well when a cancelled run left files out.
    pub fn ok(&self) -> bool {
        self.files_copied == self.files_total && self.files_failed == 0 && self.verify_mismatches == 0 && self.errors_total == 0
    }
}

struct FileJob {
    src: PathBuf,
    dst: PathBuf,
    size: u64,
    meta: fs::Metadata,
    /// Position on the source disk (see `diskorder`); 0 when not collected.
    key: u64,
    /// For a sync: the destination file the plan saw, or none when the name was free.
    old: Option<fs::Metadata>,
}

const COUNT_VERIFY_INLINE: usize = 4;
const COUNT_VERIFY_REOPEN: usize = 5;

struct Shared<'a> {
    opts: &'a Options,
    /// Set for a sync, to its destination folder: nothing there is removed or followed, and a file
    /// is only replaced while both sides are still as the plan saw them.
    additive: Option<PathBuf>,
    /// Copying into a folder that was already there: look at each target before writing it.
    check_dst: bool,
    /// The destination folder was made by this run: nothing in it may be replaced.
    fresh: bool,
    /// What this run has put in a folder that was already there, so that a second source name
    /// that leads to the same place never replaces it.
    mine: Mutex<HashSet<(u64, u64)>>,
    /// Read-only folders opened to replace a file in them, with the rights they get back.
    unlocked: Mutex<Vec<(PathBuf, fs::Permissions)>>,
    cfg: PlanConfig,
    same_volume: bool,
    src_medium: medium::Medium,
    dst_medium: medium::Medium,
    clone_unsupported: AtomicBool,
    files_total: AtomicU64,
    bytes_total: AtomicU64,
    files_done: AtomicU64,
    bytes_done: AtomicU64,
    failed: AtomicU64,
    retried: AtomicU64,
    verified: AtomicU64,
    mismatches: AtomicU64,
    /// Destinations of the files that failed: nothing may be linked to them.
    not_copied: Mutex<HashSet<PathBuf>>,
    /// Per-strategy file counts (index = `Strategy as usize`), then verify-path counts.
    counts: [AtomicU64; 6],
    dropped: Mutex<BTreeMap<String, u64>>,
    errors: Mutex<(Vec<FileError>, u64)>,
    /// Handles to close on background threads (Defender scans on close on Windows).
    closer: Option<std::sync::mpsc::SyncSender<fs::File>>,
}

impl<'a> Shared<'a> {
    /// Nothing done yet, for a destination that may hold anything.
    fn new(opts: &'a Options, src_medium: medium::Medium, dst_medium: medium::Medium, same_volume: bool) -> Self {
        Shared {
            opts,
            additive: None,
            check_dst: true,
            fresh: false,
            mine: Mutex::default(),
            unlocked: Mutex::default(),
            cfg: PlanConfig { allow_clone: opts.allow_clone, verify: opts.verify, chunk_threshold: opts.chunk_threshold },
            same_volume,
            src_medium,
            dst_medium,
            clone_unsupported: AtomicBool::new(false),
            files_total: AtomicU64::new(0),
            bytes_total: AtomicU64::new(0),
            files_done: AtomicU64::new(0),
            bytes_done: AtomicU64::new(0),
            failed: AtomicU64::new(0),
            retried: AtomicU64::new(0),
            verified: AtomicU64::new(0),
            mismatches: AtomicU64::new(0),
            not_copied: Mutex::default(),
            counts: Default::default(),
            dropped: Mutex::default(),
            errors: Mutex::default(),
            closer: None,
        }
    }
    /// Give the folders that were opened to replace a file their rights back.
    fn lock_again(&self) {
        for (dir, rights) in std::mem::take(&mut *self.unlocked.lock().unwrap()) {
            if let Err(e) = fs::set_permissions(&dir, rights) {
                self.error(&dir, "dir-metadata", &e);
            }
        }
    }
    /// Times and rights of a folder this run made, once everything is in it.
    fn finish_dir(&self, dir: &Path, src: &fs::Metadata) {
        if let Err(e) = meta::apply(dir, src, self.opts.preserve_times, self.opts.preserve_permissions) {
            self.drop_count("dir_metadata_not_applied");
            self.error(dir, "dir-metadata", &e);
        }
    }
    fn close(&self, f: fs::File) {
        match &self.closer {
            Some(tx) => {
                if let Err(e) = tx.send(f) {
                    drop(e.0);
                }
            }
            None => drop(f),
        }
    }
    fn error(&self, path: &Path, op: &'static str, e: &io::Error) {
        let mut g = self.errors.lock().unwrap();
        g.1 += 1;
        if g.0.len() < 1000 {
            g.0.push(FileError { path: path.display().to_string(), op, message: e.to_string() });
        }
    }
    fn drop_count(&self, what: &str) {
        *self.dropped.lock().unwrap().entry(what.to_string()).or_default() += 1;
    }
    fn cancelled(&self) -> bool {
        self.opts.cancelled()
    }
}

/// Copy `src` (a file or a directory) to `dst`.
///
/// A directory's *contents* go into `dst`, which is created if needed.
/// A file goes to `dst`, or into `dst` if `dst` is an existing directory.
pub fn copy(src: &Path, dst: &Path, opts: &Options) -> io::Result<Summary> {
    let start = Instant::now();
    let mut src_meta = fs::symlink_metadata(src)?;
    if src_meta.is_symlink() {
        // A link given as the source stands for the file it points to: use that file's size,
        // times and permissions (a link's own permissions let everybody write).
        let target = fs::metadata(src).ok();
        if target.as_ref().is_some_and(fs::Metadata::is_dir) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "the source is a link to a folder: name the folder itself"));
        }
        src_meta = target.filter(fs::Metadata::is_file).unwrap_or(src_meta);
    }
    // Reading a pipe can wait forever and a device can have no end.
    if fs::metadata(src).is_ok_and(|m| !m.is_file() && !m.is_dir()) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "the source is not a file or a folder: name a file or a folder"));
    }
    let is_dir = src_meta.is_dir();
    let streaming = is_dir && opts.pipeline;
    let mut scan = Scan::default();
    // Folders this run created: only they get the source's rights and times.
    let mut made_dirs: HashSet<PathBuf> = HashSet::new();
    let mut made = false;
    // Nothing can be in the way inside a folder this run creates.
    let existed = dst.is_dir();

    // A spinning source is read in on-disk order unless the user picked an order (dev-12,
    // 18,573 files HDD->SSD, medians of 5: disk order 11.9-12.2 s, tight; walk order 13.2 s,
    // swinging 10.4-16.4 s; a shared queue alone 14.0 s; robocopy /MT:32 12.3 s).
    let src_medium = medium::detect(src);
    let order = match opts.order {
        Order::BigThenWalk if is_dir && src_medium == medium::Medium::Rotational => Order::Disk,
        o => o,
    };
    if is_dir {
        check_folders(src, dst)?;
        if !existed {
            if let Some(parent) = dst.parent() {
                fs::create_dir_all(parent)?;
            }
        }
        made = !existed && create_dir(dst, &src_meta, opts).is_ok();
        if !made {
            fs::create_dir_all(dst)?;
        }
        if !existed {
            // With `..` in it, the path can lead somewhere else now that its folders exist.
            if let Err(e) = check_folders(src, dst) {
                if made {
                    let _ = fs::remove_dir(dst);
                }
                return Err(e);
            }
        }
        if !streaming {
            scan_tree(src, dst, &mut scan, &mut |_| {}, None, order == Order::Disk, opts);
        }
    } else {
        let target = if existed {
            dst.join(src.file_name().ok_or_else(|| io::Error::other("source has no file name"))?)
        } else {
            dst.to_path_buf()
        };
        if same_file(src, &target) {
            return Err(same_file_error());
        }
        if let Some(parent) = target.parent().filter(|p| !p.as_os_str().is_empty()) {
            fs::create_dir_all(parent)?;
        }
        // In a folder a link is replaced. One that was named itself stays, and its file is replaced.
        let target = if existed { target } else { behind_links(target) };
        let job = FileJob { src: src.to_path_buf(), dst: target, size: src_meta.len(), meta: src_meta.clone(), key: 0, old: None };
        opts.found(&job);
        scan.files.push(job);
    }
    let t_scan = start.elapsed().as_secs_f64();

    let volume_probe = if is_dir { dst.to_path_buf() } else { scan.files[0].dst.parent().map_or(dst.to_path_buf(), Path::to_path_buf) };
    let dst_medium = medium::detect(&volume_probe);
    let threads = if opts.threads == 0 {
        plan::auto_threads(src_medium, dst_medium, std::thread::available_parallelism().map_or(4, |n| n.get()))
    } else {
        opts.threads
    };
    // Self-tuning only when the user didn't fix a thread count; it starts from the route default.
    let adaptive = opts.adaptive && opts.threads == 0 && !streaming;
    let threads_max = plan::max_threads(src_medium, dst_medium);
    let mut final_threads = threads;
    let mut governor: Vec<govern::Step> = Vec::new();

    let mut closers = Vec::new();
    let closer = (opts.deferred_close > 0).then(|| {
        let (tx, rx) = std::sync::mpsc::sync_channel::<fs::File>(4096);
        let rx = Arc::new(Mutex::new(rx));
        for _ in 0..opts.deferred_close {
            let rx = rx.clone();
            closers.push(std::thread::spawn(move || loop {
                let next = rx.lock().unwrap().recv();
                match next {
                    Ok(f) => drop(f),
                    Err(_) => return,
                }
            }));
        }
        tx
    });

    let mut shared = Shared::new(opts, src_medium, dst_medium, same_volume(src, &volume_probe));
    shared.closer = closer;
    shared.check_dst = if is_dir { !made } else { existed };
    shared.fresh = made;
    shared.files_total = AtomicU64::new(scan.files.len() as u64);
    shared.bytes_total = AtomicU64::new(scan.files.iter().map(|f| f.size).sum());

    let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build().map_err(io::Error::other)?;
    let t_mkdir;
    if streaming {
        // Scanner thread walks the tree, creates folders as it meets them (parents come first)
        // and hands files to the copy workers immediately: copying starts before scanning ends.
        let (tx, rx) = std::sync::mpsc::sync_channel::<FileJob>(16_384);
        let sh = &shared;
        let (s2, created) = std::thread::scope(|sc| {
            let scanner = sc.spawn(move || {
                let mut s2 = Scan::default();
                let mut created = Vec::new();
                scan_tree(src, dst, &mut s2, &mut |job: FileJob| {
                    sh.files_total.fetch_add(1, Relaxed);
                    sh.bytes_total.fetch_add(job.size, Relaxed);
                    let _ = tx.send(job);
                }, Some(&mut created), false, opts);
                (s2, created)
            });
            pool.install(|| rx.into_iter().par_bridge().for_each(|job| work(sh, &job)));
            scanner.join().expect("scanner thread panicked")
        });
        scan = s2;
        made_dirs.extend(created);
        t_mkdir = t_scan;
    } else {
        // Directories first: one depth level at a time (parents before children), each level
        // in parallel. Walk order already lists parents before children.
        let created = Mutex::new(Vec::new());
        let mut by_depth: BTreeMap<usize, Vec<&(PathBuf, fs::Metadata)>> = BTreeMap::new();
        for dir in &scan.dirs {
            by_depth.entry(dir.0.components().count()).or_default().push(dir);
        }
        pool.install(|| {
            for level in by_depth.values() {
                level.par_iter().for_each(|(d, m)| match create_dir(d, m, opts) {
                    Ok(()) => created.lock().unwrap().push(d.clone()),
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists && d.is_dir() => {}
                    Err(e) => shared.error(d, "mkdir", &e),
                });
            }
        });
        made_dirs.extend(created.into_inner().unwrap());
        t_mkdir = start.elapsed().as_secs_f64();
        match order {
            // Biggest first: a giant file started last would leave every other thread idle at the end.
            Order::SizeDesc => scan.files.sort_unstable_by_key(|f| std::cmp::Reverse(f.size)),
            Order::Walk => {}
            // Stable: files with no key (u64::MAX) keep walk order at the end.
            Order::Disk => scan.files.sort_by_key(|f| f.key),
            Order::BigThenWalk => {
                let t = opts.chunk_threshold;
                // Stable sort keeps walk order inside each group.
                scan.files.sort_by_key(|f| if f.size >= t { (0, std::cmp::Reverse(f.size)) } else { (1, std::cmp::Reverse(0)) });
            }
        }
        let sh = &shared;
        if adaptive {
            // Self-tuning: a gate admits `limit` workers at a time; a controller thread moves the
            // limit by measured throughput. Work units: one per file plus one per 256 KiB.
            let gate = govern::Gate::new(threads);
            let next = std::sync::atomic::AtomicUsize::new(0);
            let finished = AtomicBool::new(false);
            let files = &scan.files;
            let max = threads_max;
            let trace = std::thread::scope(|sc| {
                let ctl = sc.spawn(|| {
                    govern::control(
                        &gate,
                        max,
                        &finished,
                        || sh.files_done.load(Relaxed) as f64 + sh.bytes_done.load(Relaxed) as f64 / 262_144.0,
                        || sh.files_done.load(Relaxed),
                    )
                });
                let workers: Vec<_> = (0..max)
                    .map(|_| {
                        sc.spawn(|| loop {
                            gate.acquire();
                            let i = next.fetch_add(1, Relaxed);
                            let Some(job) = files.get(i) else {
                                gate.release();
                                return;
                            };
                            work(sh, job);
                            gate.release();
                        })
                    })
                    .collect();
                for w in workers {
                    let _ = w.join();
                }
                finished.store(true, Relaxed);
                ctl.join().unwrap_or_default()
            });
            final_threads = gate.limit();
            governor = trace;
        } else if opts.queue || order == Order::Disk {
            // Disk order only pays off if all threads read near each other: one shared queue,
            // not rayon's split ranges (which would send each thread to a far part of the disk).
            // One shared cursor: every thread takes the next file in order, so all threads work
            // through the same folders together (like robocopy), instead of rayon's split ranges.
            let next = std::sync::atomic::AtomicUsize::new(0);
            let files = &scan.files;
            std::thread::scope(|sc| {
                for _ in 0..threads {
                    sc.spawn(|| loop {
                        let i = next.fetch_add(1, Relaxed);
                        let Some(job) = files.get(i) else { return };
                        work(sh, job);
                    });
                }
            });
        } else {
            pool.install(|| scan.files.par_iter().for_each(|job| work(sh, job)));
        }
    }
    for (p, e) in &scan.errors {
        shared.error(p, "scan", e);
    }
    for (k, v) in &scan.dropped {
        *shared.dropped.lock().unwrap().entry(k.clone()).or_default() += v;
    }

    let t_copy = start.elapsed().as_secs_f64();
    // Every handle must be closed before links, directory times and the summary.
    drop(shared.closer.take());
    for t in closers {
        let _ = t.join();
    }

    if !shared.fresh {
        shared.mine.lock().unwrap().extend(made_dirs.iter().filter_map(|d| name_id(d)));
    }
    let hardlinks_created = pool.install(|| make_hardlinks(&shared, &scan.hardlinks));
    let symlinks_created = make_symlinks(&shared, &scan.symlinks);
    shared.lock_again();

    // Directory timestamps last, after every child exists (creating children changes a
    // directory's mtime; setting a child's times does not). Order between folders doesn't matter.
    pool.install(|| {
        scan.dirs.par_iter().filter(|(d, _)| made_dirs.contains(d)).for_each(|(d, m)| shared.finish_dir(d, m))
    });
    if made {
        if let Err(e) = meta::apply(dst, &src_meta, opts.preserve_times, opts.preserve_permissions) {
            shared.error(dst, "dir-metadata", &e);
        }
    }

    let elapsed = start.elapsed().as_secs_f64();
    let bytes = shared.bytes_done.load(Relaxed);
    let failed = shared.failed.load(Relaxed);
    let (errors, errors_total) = shared.errors.into_inner().unwrap();
    Ok(Summary {
        files_total: shared.files_total.load(Relaxed),
        files_copied: shared.files_done.load(Relaxed) - failed,
        files_failed: failed,
        retries: shared.retried.load(Relaxed),
        bytes_copied: bytes,
        dirs_created: made_dirs.len() as u64,
        symlinks_created,
        hardlinks_created,
        verified_files: shared.verified.load(Relaxed),
        verify_mismatches: shared.mismatches.load(Relaxed),
        elapsed_secs: elapsed,
        throughput_mb_s: if elapsed > 0.0 { bytes as f64 / elapsed / 1e6 } else { 0.0 },
        threads: final_threads,
        governor,
        src_medium: Some(shared.src_medium),
        dst_medium: Some(shared.dst_medium),
        strategies: {
            let names = ["clone", "os_copy", "buffered", "chunked", "verify_inline", "verify_reopen"];
            names.iter().zip(&shared.counts).filter_map(|(n, c)| {
                let v = c.load(Relaxed);
                (v > 0).then(|| (n.to_string(), v))
            }).collect()
        },
        dropped: shared.dropped.into_inner().unwrap(),
        limitations: meta::limitations(),
        errors,
        errors_total,
        phases: vec![("scan", t_scan), ("mkdir", t_mkdir - t_scan), ("copy", t_copy - t_mkdir), ("finish", elapsed - t_copy)],
    })
}

/// Errors worth retrying: they often clear up on their own within moments.
fn is_transient(e: &io::Error) -> bool {
    use io::ErrorKind::*;
    if matches!(e.kind(), Interrupted | TimedOut | ConnectionReset | ConnectionAborted | WouldBlock) {
        return true;
    }
    // Windows: a file in use is often reported as access denied. ERROR_SHARING_VIOLATION 32,
    // ERROR_LOCK_VIOLATION 33, ERROR_NETNAME_DELETED 64, ERROR_UNEXP_NET_ERR 59,
    // ERROR_SEM_TIMEOUT 121, ERROR_DELETE_PENDING 303.
    cfg!(windows) && (e.kind() == PermissionDenied || matches!(e.raw_os_error(), Some(32 | 33 | 59 | 64 | 121 | 303)))
}

/// One file, as run by a worker thread.
fn work(sh: &Shared, job: &FileJob) {
    let live = sh.opts.live.as_deref();
    if let Some(live) = live {
        live.wait();
    }
    if sh.cancelled() {
        return;
    }
    if let Some(live) = live {
        live.start(&job.src);
    }
    let meter = Meter::new(live, sh.opts.cancel.as_deref());
    let mut result = copy_one(sh, job, &meter);
    // Transient failures (an SMB share still finishing a delete, a file briefly locked by an
    // antivirus or indexer, a network hiccup) get a few retries with growing pauses.
    for attempt in 0..sh.opts.retries {
        match &result {
            Err((_, e)) if is_transient(e) && !sh.cancelled() => {
                std::thread::sleep(std::time::Duration::from_millis(100 << (2 * attempt.min(4))));
                sh.retried.fetch_add(1, Relaxed);
                result = copy_one(sh, job, &meter);
            }
            _ => break,
        }
    }
    match result {
        Ok(()) => {
            sh.bytes_done.fetch_add(job.size, Relaxed);
            meter.finish(job.size);
        }
        // Stopped in the middle of the file: it counts as never started.
        Err((STOPPED, _)) => return,
        Err((op, e)) => {
            meter.finish(0);
            sh.failed.fetch_add(1, Relaxed);
            sh.not_copied.lock().unwrap().insert(job.dst.clone());
            sh.error(&job.src, op, &e);
        }
    }
    let files_done = sh.files_done.fetch_add(1, Relaxed) + 1;
    if let Some(cb) = &sh.opts.progress {
        cb(Progress {
            files_done,
            files_total: sh.files_total.load(Relaxed),
            bytes_done: sh.bytes_done.load(Relaxed),
            bytes_total: sh.bytes_total.load(Relaxed),
        });
    }
}

/// The step that failed when a copy was stopped in the middle of a file.
const STOPPED: &str = "stopped";

/// How one file is written.
#[derive(Clone, Copy, PartialEq)]
enum Way {
    /// Under its own name, which has to be free.
    New,
    /// Under a temporary name, moved over the target when it is complete.
    Beside,
    /// Straight to what the target names, such as a device. It is not ours to remove.
    Through,
}

/// A name next to `dst` that nothing else has.
fn temp_name(dst: &Path) -> PathBuf {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    // The time tells apart two computers that write to one share with the same process number.
    let now = std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.subsec_nanos());
    dst.with_file_name(format!(".copywiz-{}-{now:x}-{}", std::process::id(), COUNT.fetch_add(1, Relaxed)))
}

/// Create the empty file a copy is written into. It fails when the name is taken.
fn claim(sh: &Shared, job: &FileJob, out: &Path, replacing: bool) -> io::Result<()> {
    let done = prim::claim(out, &job.meta);
    // Writing over a file needs no right to change its folder, so replacing one must not either.
    #[cfg(unix)]
    let done = done.or_else(|e| {
        if replacing && e.kind() == io::ErrorKind::PermissionDenied && unlock(sh, out) {
            prim::claim(out, &job.meta)
        } else {
            Err(e)
        }
    });
    #[cfg(not(unix))]
    let _ = (sh, replacing);
    done.map_err(|e| if e.kind() == io::ErrorKind::AlreadyExists { taken_error() } else { e })
}

/// Let us write in the folder of `file` until the copy is done. Only its owner can.
#[cfg(unix)]
fn unlock(sh: &Shared, file: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    let Some(dir) = file.parent() else { return false };
    let mut unlocked = sh.unlocked.lock().unwrap();
    if unlocked.iter().any(|(d, _)| d == dir) {
        return true;
    }
    let Ok(rights) = fs::metadata(dir).map(|m| m.permissions()) else { return false };
    let open = fs::Permissions::from_mode(rights.mode() | 0o200);
    if rights.mode() & 0o200 != 0 || fs::set_permissions(dir, open).is_err() {
        return false;
    }
    unlocked.push((dir.to_path_buf(), rights));
    true
}

/// Remove a file of ours that did not become a copy.
fn discard(path: &Path) {
    // Windows does not remove a read-only file.
    let _ = prim::prepare_dst(path);
    let _ = fs::remove_file(path);
}

/// What has to hold before the written file counts as the copy.
fn check(
    sh: &Shared,
    job: &FileJob,
    out: &Path,
    handle: Option<&fs::File>,
    digest: Option<Digest>,
    inline_pair: Option<(blake3::Hash, blake3::Hash)>,
) -> Result<(), (&'static str, io::Error)> {
    // A network drive may report a full disk or quota only when the data is sent.
    if sh.dst_medium == medium::Medium::Network {
        let sent = match handle {
            Some(f) => f.sync_data(),
            #[cfg(unix)]
            None => fs::File::open(out).and_then(|f| f.sync_data()),
            // The OS copy of Windows reports this itself.
            #[cfg(not(unix))]
            None => Ok(()),
        };
        sent.map_err(|e| ("sync", e))?;
    }
    if !sh.opts.verify {
        return Ok(());
    }
    match inline_pair {
        // Hashed through the copy's own handles: no reopen needed.
        Some((a, b)) => {
            sh.counts[COUNT_VERIFY_INLINE].fetch_add(1, Relaxed);
            sh.verified.fetch_add(1, Relaxed);
            if a != b {
                sh.mismatches.fetch_add(1, Relaxed);
                return Err(("verify", io::Error::new(io::ErrorKind::InvalidData, "BLAKE3 mismatch after copy")));
            }
            Ok(())
        }
        None => {
            if digest.is_none() {
                sh.counts[COUNT_VERIFY_REOPEN].fetch_add(1, Relaxed);
            }
            verify(sh, job, out, digest).map_err(|e| ("verify", e))
        }
    }
}

/// Give the new file what writing over the old one would have left in place.
#[cfg(unix)]
fn keep_from_old(sh: &Shared, job: &FileJob, out: &Path, old: &fs::Metadata, strategy: Strategy) {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    // Best effort: only root may give a file to another owner.
    let _ = meta::apply_owner(out, old);
    if !sh.opts.preserve_permissions && strategy != Strategy::OsCopy {
        let mode = old.mode() & (job.meta.mode() | 0o200) & 0o777;
        let _ = fs::set_permissions(out, fs::Permissions::from_mode(mode));
    }
}

/// Move the finished copy `new` to its name, over the file that may be there.
fn place(sh: &Shared, job: &FileJob, new: &Path) -> io::Result<()> {
    let dst = &job.dst;
    // Held over the rename: two names that lead to one place must not both pass the check.
    let mut mine = sh.mine.lock().unwrap();
    let old = fs::symlink_metadata(dst).ok();
    if old.is_some() && name_id(dst).is_some_and(|id| mine.contains(&id)) {
        return Err(taken_error());
    }
    if let Some(root) = &sh.additive {
        as_planned(root, job, new)?;
        // The name was free: take it only if it still is.
        if job.old.is_none() {
            take_free_name(new, dst)?;
            mine.extend(name_id(dst));
            return Ok(());
        }
    }
    // A file that could not be written over is not replaced either.
    let old = old.filter(fs::Metadata::is_file).map(|m| m.permissions());
    if let Some(rights) = &old {
        if rights.readonly() {
            // Its owner may replace it. On Unix this changes nothing and fails for anyone else.
            #[cfg(unix)]
            fs::set_permissions(dst, rights.clone())?;
            #[cfg(not(unix))]
            prim::prepare_dst(dst)?;
        } else if let Err(e) = fs::OpenOptions::new().write(true).open(dst) {
            if e.kind() == io::ErrorKind::PermissionDenied {
                return Err(e);
            }
        }
    }
    let placed = fs::rename(new, dst);
    match &placed {
        Ok(()) => mine.extend(name_id(dst)),
        Err(_) => {
            if let Some(rights) = old.filter(fs::Permissions::readonly) {
                let _ = fs::set_permissions(dst, rights);
            }
        }
    }
    placed
}

/// Refuse to write `dst` of a sync when a link or something that is not a file or folder is now
/// in the way, anywhere from the destination folder down.
fn nothing_in_the_way(root: &Path, dst: &Path) -> io::Result<()> {
    for path in dst.ancestors().take_while(|p| p.starts_with(root)) {
        let Some(meta) = look(path)? else { continue };
        let fits = if path == dst { meta.is_file() } else { meta.is_dir() };
        if !fits {
            return Err(io::Error::other("the destination changed during the sync: a link, folder or special file is in the way"));
        }
    }
    Ok(())
}

/// What has the name `path`, if anything. A link stays a link; a volume mounted as a folder is
/// that folder, as for a copy.
fn look(path: &Path) -> io::Result<Option<fs::Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_symlink() && !is_link(path, &meta) => fs::metadata(path).map(Some),
        Ok(meta) => Ok(Some(meta)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// Give the finished copy `new` the name `dst` only while nothing has it.
fn take_free_name(new: &Path, dst: &Path) -> io::Result<()> {
    // Also for disks that have no single step for it, such as some network and FUSE mounts.
    #[cfg(unix)]
    let taken = wiz_base::save::persist_new(tempfile::TempPath::try_from_path(new)?, dst);
    // `persist_new` would drop the read-only and hidden attributes of the copy on Windows.
    #[cfg(not(unix))]
    let taken = wiz_base::save::rename_new(new, dst);
    taken.map_err(|e| match e.kind() {
        io::ErrorKind::AlreadyExists => io::Error::new(e.kind(), "a file appeared under this name during the sync"),
        _ => e,
    })
}

/// What a sync checks just before the staged copy takes its name.
fn as_planned(root: &Path, job: &FileJob, new: &Path) -> io::Result<()> {
    nothing_in_the_way(root, &job.dst)?;
    let same = |path: &Path, planned: &fs::Metadata| {
        fs::symlink_metadata(path).is_ok_and(|now| now.is_file() && now.len() == planned.len() && now.modified().ok() == planned.modified().ok())
    };
    if !same(&job.src, &job.meta) || fs::metadata(new)?.len() != job.size {
        return Err(io::Error::other("the source changed during the sync"));
    }
    if job.old.as_ref().is_some_and(|old| !same(&job.dst, old)) {
        return Err(io::Error::other("the destination file changed during the sync"));
    }
    Ok(())
}

fn taken_error() -> io::Error {
    io::Error::new(
        io::ErrorKind::AlreadyExists,
        "a file copied just before has this name (the destination drive may not tell the two names apart): copy this one under another name",
    )
}

fn copy_one(sh: &Shared, job: &FileJob, meter: &Meter) -> Result<(), (&'static str, io::Error)> {
    if let Some(root) = &sh.additive {
        nothing_in_the_way(root, &job.dst).map_err(|e| ("prepare", e))?;
    } else if sh.check_dst {
        clear_target(job).map_err(|e| ("prepare", e))?;
    }
    // What the finished copy replaces. A folder made by this run had nothing in it.
    let old = if sh.fresh { None } else { fs::symlink_metadata(&job.dst).ok() };
    let way = match &old {
        _ if sh.fresh => Way::New,
        // A device is written to as it is. With a folder or a loop of links that fails.
        Some(m) if !m.is_file() => Way::Through,
        _ => Way::Beside,
    };
    let facts = FileFacts {
        size: job.size,
        same_volume: sh.same_volume,
        clone_known_unsupported: sh.clone_unsupported.load(Relaxed),
        src_medium: sh.src_medium,
        dst_medium: sh.dst_medium,
    };
    let mut strategy = sh.opts.force_strategy.unwrap_or_else(|| choose_strategy(&facts, &sh.cfg));
    if meta::has_setid(&job.meta) {
        // The clone and OS copies would briefly give the new file these bits under our own user.
        strategy = Strategy::Buffered;
    } else if way == Way::Through && strategy == Strategy::Clone {
        // A clone is always a new file.
        strategy = Strategy::OsCopy;
    }
    let mut times_done = false;
    let mut inline_pair: Option<(blake3::Hash, blake3::Hash)> = None;
    let (out, digest, handle) = loop {
        let out = if way == Way::Beside { temp_name(&job.dst) } else { job.dst.clone() };
        // The other ways of copying write over what has the name, so take a free one first.
        // A clone, and the OS copy of Windows, refuse a taken name by themselves.
        let claimed = way != Way::Through && strategy != Strategy::Clone && !(cfg!(windows) && strategy == Strategy::OsCopy);
        if claimed {
            claim(sh, job, &out, old.is_some()).map_err(|e| ("copy", e))?;
        }
        let attempt = match strategy {
            Strategy::Clone => reflink_copy::reflink(&job.src, &out).map(|()| (None, None)),
            Strategy::OsCopy => {
                // Unbuffered only between local disks: over SMB it is reported to hurt.
                let local = sh.src_medium != medium::Medium::Network && sh.dst_medium != medium::Medium::Network;
                let unbuffered = local && job.size >= sh.opts.unbuffered_threshold;
                let how = prim::WinCopy {
                    unbuffered,
                    times: win_times(sh, job),
                    verify: sh.opts.verify,
                    copyfile2: sh.opts.copyfile2,
                    // COPY_FILE_FAIL_IF_EXISTS
                    extra_flags: sh.opts.win_copy_flags | u32::from(way != Way::Through),
                };
                prim::os_copy(&job.src, &out, &how, meter).map(|out| {
                    times_done = out.times_done;
                    inline_pair = out.hashes;
                    (None, None)
                })
            }
            Strategy::Buffered => prim::buffered_copy(&job.src, &out, &job.meta, job.size, sh.opts.verify, sh.opts.win_src_flags, meter).map(|(pair, f)| {
                // Both digests came back from open handles: no reopen needed to verify.
                if let Some((Digest::Whole(a), b)) = pair {
                    inline_pair = Some((a, b));
                }
                (None, Some(f))
            }),
            Strategy::Chunked => prim::chunked_copy(&job.src, &out, &job.meta, job.size, sh.opts.chunk_size, sh.opts.verify, meter)
                .map(|(d, f)| (d, Some(f))),
        };
        match attempt {
            Ok((digest, handle)) => break (out, digest, handle),
            Err(e) => {
                meter.undo();
                if way != Way::Through && e.kind() == io::ErrorKind::AlreadyExists {
                    return Err(("copy", taken_error()));
                }
                // Remove only what this run made.
                if claimed || way == Way::Beside {
                    discard(&out);
                }
                if sh.cancelled() {
                    return Err((STOPPED, e));
                }
                if strategy == Strategy::Clone {
                    sh.clone_unsupported.store(true, Relaxed);
                }
                match fallback(strategy, &facts, &sh.cfg) {
                    Some(next) => strategy = next,
                    None => return Err(("copy", e)),
                }
            }
        }
    };
    sh.counts[strategy as usize].fetch_add(1, Relaxed);

    if let Err(e) = check(sh, job, &out, handle.as_ref(), digest, inline_pair) {
        if way != Way::Through {
            drop(handle);
            discard(&out);
        }
        return Err(e);
    }

    #[cfg(unix)]
    if let (Way::Beside, Some(old)) = (way, &old) {
        keep_from_old(sh, job, &out, old, strategy);
    }
    let applied = match &handle {
        // We wrote the file ourselves: set metadata on the open handle, no reopen.
        Some(f) => meta::apply_handle(f, &job.meta, sh.opts.preserve_times, sh.opts.preserve_permissions),
        // The OS copy already carries attributes/permissions over; don't pay for setting them again.
        None => meta::apply(
            &out,
            &job.meta,
            sh.opts.preserve_times && !times_done,
            sh.opts.preserve_permissions && strategy != Strategy::OsCopy,
        ),
    };
    if let Some(f) = handle {
        sh.close(f);
    }
    if let Err(e) = applied {
        sh.drop_count("file_metadata_not_applied");
        sh.error(&job.dst, "metadata", &e);
    }
    if meta::has_setid(&job.meta) {
        sh.drop_count("setuid_setgid_not_preserved");
    }
    #[cfg(unix)]
    if sh.opts.preserve_owner && meta::apply_owner(&out, &job.meta).is_err() {
        sh.drop_count("owner_not_preserved");
    }
    if way == Way::Beside {
        if let Err(e) = place(sh, job, &out) {
            discard(&out);
            return Err(("replace", e));
        }
    }
    Ok(())
}

/// Windows: (creation, last access) FILETIMEs for CopyFileExW to stamp during the copy.
fn win_times(sh: &Shared, job: &FileJob) -> Option<(u64, u64)> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        sh.opts.preserve_times.then(|| (job.meta.creation_time(), job.meta.last_access_time()))
    }
    #[cfg(not(windows))]
    {
        let _ = (sh, job);
        None
    }
}

fn verify(sh: &Shared, job: &FileJob, out: &Path, digest: Option<Digest>) -> io::Result<()> {
    let chunk = sh.opts.chunk_size;
    let (expected, shape) = match digest {
        // Hashed during the copy: only the destination needs reading.
        Some(d) => (d.clone(), d),
        // Clone / OS copy never showed us the bytes: hash the source too.
        None => {
            let shape = if job.size >= sh.opts.chunk_threshold {
                Digest::Chunks(Vec::new())
            } else {
                Digest::Whole(blake3::hash(b""))
            };
            (prim::hash_like(&job.src, job.size, chunk, &shape)?, shape)
        }
    };
    let actual = prim::hash_like(out, job.size, chunk, &shape)?;
    sh.verified.fetch_add(1, Relaxed);
    if actual != expected {
        sh.mismatches.fetch_add(1, Relaxed);
        return Err(io::Error::new(io::ErrorKind::InvalidData, "BLAKE3 mismatch after copy"));
    }
    Ok(())
}

fn make_symlinks(sh: &Shared, links: &[(PathBuf, PathBuf)]) -> u64 {
    let mut made = 0;
    for (src, dst) in links {
        if sh.cancelled() {
            sh.error(src, "symlink", &cancelled_error());
            break;
        }
        let result = fs::read_link(src).and_then(|target| {
            #[cfg(unix)]
            {
                place_link(sh, dst, |at| std::os::unix::fs::symlink(&target, at))
            }
            #[cfg(windows)]
            {
                // Ask the link itself: following it could contact a server named by the source tree.
                use std::os::windows::fs::FileTypeExt;
                if fs::symlink_metadata(src)?.file_type().is_symlink_dir() {
                    place_link(sh, dst, |at| std::os::windows::fs::symlink_dir(&target, at))
                } else {
                    place_link(sh, dst, |at| std::os::windows::fs::symlink_file(&target, at))
                }
            }
        });
        match result {
            Ok(()) => made += 1,
            Err(e) => {
                sh.drop_count("symlinks_not_created");
                sh.error(src, "symlink", &e);
            }
        }
    }
    made
}

fn make_hardlinks(sh: &Shared, links: &[(PathBuf, FileJob)]) -> u64 {
    let mut made = 0;
    for (first_dst, job) in links {
        let dst = &job.dst;
        if sh.cancelled() {
            sh.error(dst, "hardlink", &cancelled_error());
            break;
        }
        let failed = sh.not_copied.lock().unwrap().contains(first_dst);
        let result = if failed {
            Err(io::Error::other("the file it links to was not copied"))
        } else {
            place_link(sh, dst, |at| fs::hard_link(first_dst, at))
        };
        match result {
            Ok(()) => made += 1,
            // The data matters more than the link: give this name a copy of its own.
            Err(e) if no_hard_links(&e) => {
                sh.drop_count("hardlinks_not_recreated");
                sh.files_total.fetch_add(1, Relaxed);
                sh.bytes_total.fetch_add(job.size, Relaxed);
                sh.opts.found(job);
                work(sh, job);
            }
            Err(e) => {
                sh.drop_count("hardlinks_not_recreated");
                sh.error(dst, "hardlink", &e);
            }
        }
    }
    made
}

/// Whether a drive refused a hard link because it has none, or no more for this file.
fn no_hard_links(e: &io::Error) -> bool {
    let codes: &[i32] = if cfg!(windows) {
        // ERROR_INVALID_FUNCTION, ERROR_NOT_SUPPORTED, ERROR_TOO_MANY_LINKS
        &[1, 50, 1142]
    } else if cfg!(any(target_os = "linux", target_os = "android")) {
        // EPERM, EMLINK, ENOSYS, EOPNOTSUPP
        &[1, 31, 38, 95]
    } else {
        // The same on macOS and the BSDs, where ENOTSUP can be a number of its own.
        &[1, 31, 45, 78, 102]
    };
    e.raw_os_error().is_some_and(|code| codes.contains(&code))
}

/// Put a link at `dst`. What is there already goes only once its replacement exists, and what this
/// run put there stays.
fn place_link(sh: &Shared, dst: &Path, make: impl Fn(&Path) -> io::Result<()>) -> io::Result<()> {
    let mut mine = sh.mine.lock().unwrap();
    match make(dst) {
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        done => {
            done?;
            mine.extend(name_id(dst));
            return Ok(());
        }
    }
    if sh.fresh || name_id(dst).is_some_and(|id| mine.contains(&id)) {
        return Err(taken_error());
    }
    let new = temp_name(dst);
    make(&new)?;
    let placed = fs::rename(&new, dst).or_else(|_| {
        // An empty folder has to go first.
        fs::remove_file(dst).or_else(|_| fs::remove_dir(dst))?;
        fs::rename(&new, dst)
    });
    // Still there after a failure, or when `dst` already was a link to the same file.
    let _ = fs::remove_file(&new).or_else(|_| fs::remove_dir(&new));
    if placed.is_ok() {
        mine.extend(name_id(dst));
    }
    placed
}

fn cancelled_error() -> io::Error {
    io::Error::new(io::ErrorKind::Interrupted, "the copy was cancelled")
}

#[derive(Default)]
struct Scan {
    dirs: Vec<(PathBuf, fs::Metadata)>,
    files: Vec<FileJob>,
    /// (source link, destination path)
    symlinks: Vec<(PathBuf, PathBuf)>,
    /// (destination of the first copy, the file that gets a link to it)
    hardlinks: Vec<(PathBuf, FileJob)>,
    errors: Vec<(PathBuf, io::Error)>,
    dropped: BTreeMap<String, u64>,
}

/// Walk `src`. Files go to `sink`, or into `scan.files` when the sink is the no-op used by
/// the two-pass mode. With `mkdir` set, folders are created as they are met (streaming mode).
fn scan_tree(
    src: &Path,
    dst: &Path,
    scan: &mut Scan,
    sink: &mut dyn FnMut(FileJob),
    mut mkdir: Option<&mut Vec<PathBuf>>,
    keys: bool,
    opts: &Options,
) {
    let streaming = mkdir.is_some();
    #[cfg(unix)]
    let mut seen_inodes: std::collections::HashMap<(u64, u64), PathBuf> = Default::default();
    // Windows: disk keys come from one extra listing per folder (no per-file open).
    let mut folder_keys: std::collections::HashMap<PathBuf, std::collections::HashMap<std::ffi::OsString, u64>> =
        Default::default();
    let win_keys = keys && cfg!(windows);
    if win_keys {
        folder_keys.insert(src.to_path_buf(), diskorder::dir_keys(src));
    }

    let mut entries = walkdir::WalkDir::new(src).min_depth(1).follow_links(false).into_iter();
    while let Some(entry) = entries.next() {
        if opts.cancelled() {
            // What was not seen is missing from the totals, so say it.
            scan.errors.push((src.to_path_buf(), cancelled_error()));
            break;
        }
        let entry = match entry {
            Ok(e) => e,
            Err(e) => {
                let p = e.path().map_or(src.to_path_buf(), Path::to_path_buf);
                scan.errors.push((p, e.into()));
                continue;
            }
        };
        let rel = entry.path().strip_prefix(src).expect("walkdir stays under root");
        let target = dst.join(rel);
        let ft = entry.file_type();
        if ft.is_symlink() {
            scan.symlinks.push((entry.path().to_path_buf(), target));
            continue;
        }
        let meta = match entry.metadata() {
            Ok(m) => m,
            Err(e) => {
                scan.errors.push((entry.path().to_path_buf(), e.into()));
                continue;
            }
        };
        if ft.is_dir() {
            // Writing through a link left at the destination would put files outside it.
            if let Err(e) = remove_link(&target) {
                scan.errors.push((target, e));
                entries.skip_current_dir();
                continue;
            }
            if let Some(n) = mkdir.as_deref_mut() {
                match create_dir(&target, &meta, opts) {
                    Ok(()) => n.push(target.clone()),
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists && target.is_dir() => {}
                    Err(e) => scan.errors.push((target.clone(), e)),
                }
            }
            if win_keys {
                folder_keys.insert(entry.path().to_path_buf(), diskorder::dir_keys(entry.path()));
            }
            scan.dirs.push((target, meta));
        } else if ft.is_file() {
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                if meta.nlink() > 1 {
                    let key = (meta.dev(), meta.ino());
                    if let Some(first) = seen_inodes.get(&key) {
                        let job = FileJob { src: entry.path().to_path_buf(), dst: target, size: meta.len(), meta, key: 0, old: None };
                        scan.hardlinks.push((first.clone(), job));
                        continue;
                    }
                    seen_inodes.insert(key, target.clone());
                }
            }
            let key = if !keys {
                0
            } else if win_keys {
                entry.path().parent().and_then(|p| folder_keys.get(p)).and_then(|m| m.get(entry.file_name())).copied().unwrap_or(u64::MAX)
            } else {
                inode(&meta)
            };
            let job = FileJob { src: entry.path().to_path_buf(), dst: target, size: meta.len(), meta, key, old: None };
            opts.found(&job);
            if streaming {
                sink(job);
            } else {
                scan.files.push(job);
            }
        } else {
            *scan.dropped.entry("special_files_skipped".into()).or_default() += 1;
        }
    }
}

/// Create one folder. On Unix it starts with the source folder's access rights, so a private
/// folder is not open to others while it fills up.
fn create_dir(path: &Path, src: &fs::Metadata, opts: &Options) -> io::Result<()> {
    #[allow(unused_mut)]
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    if opts.preserve_permissions {
        use std::os::unix::fs::{DirBuilderExt, MetadataExt};
        builder.mode(src.mode() & 0o777 | 0o700);
    }
    #[cfg(not(unix))]
    let _ = (src, opts);
    builder.create(path)
}

/// Whether `path` is a symbolic link or a junction.
fn is_link(path: &Path, meta: &fs::Metadata) -> bool {
    // A volume mounted as a folder looks like a junction to its root, but it belongs to the destination.
    #[cfg(windows)]
    if meta.is_symlink() && fs::read_link(path).is_ok_and(|t| t.to_str().is_some_and(|t| t.starts_with(r"\\?\Volume{") && t.ends_with(r"}\"))) {
        return false;
    }
    #[cfg(not(windows))]
    let _ = path;
    meta.is_symlink()
}

/// Remove `path` if it is a link; leave anything else alone.
fn remove_link(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(m) if is_link(path, &m) => fs::remove_file(path).or_else(|_| fs::remove_dir(path)),
        _ => Ok(()),
    }
}

/// Where a copy to `dst` ends up when that is a link to a file, also when nothing is there yet.
fn behind_links(dst: PathBuf) -> PathBuf {
    if fs::metadata(&dst).is_ok_and(|m| !m.is_file()) {
        return dst;
    }
    let mut end = dst.clone();
    // Linux follows this many. More is a loop, and writing to it reports that.
    for _ in 0..40 {
        let Ok(to) = fs::read_link(&end) else { return end };
        end = end.parent().unwrap_or(Path::new("")).join(to);
    }
    dst
}

/// Make sure writing `job.dst` changes neither a file outside the destination nor the source.
/// A file with more names needs nothing: it is replaced, and the other names keep the old one.
fn clear_target(job: &FileJob) -> io::Result<()> {
    let Ok(meta) = fs::symlink_metadata(&job.dst) else { return Ok(()) };
    if !is_link(&job.dst, &meta) {
        // Opening a pipe can wait forever, and a device would get the data.
        if !meta.is_file() && !meta.is_dir() {
            return Err(io::Error::other("a device, a pipe or a socket has this name"));
        }
        return if same_file(&job.src, &job.dst) { Err(same_file_error()) } else { Ok(()) };
    }
    // Keep what is there if the source can't be read.
    fs::File::open(&job.src)?;
    remove_link(&job.dst)
}

fn same_file_error() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, "source and destination are the same file")
}

/// Refuse a folder copy that would write into its own source.
fn check_folders(src: &Path, dst: &Path) -> io::Result<()> {
    let refuse = |why| Err(io::Error::new(io::ErrorKind::InvalidInput, why));
    // The nearest folder that exists decides, so that a refused copy leaves no new folders behind.
    let full = std::path::absolute(dst)?;
    let nearest = full.ancestors().find(|p| p.exists()).unwrap_or(&full);
    let (from, to) = (real(src)?, real(nearest)?);
    // Compare identities too: one folder can have several paths (bind mounts, mapped drives).
    if inside(&to, &from) {
        return refuse("the destination is the source folder or lies inside it");
    }
    // Copying `d/sub` onto `d` writes to `d/sub` if the source has a `sub` of its own.
    for (from, to) in [(from, to), (std::path::absolute(src)?, full.clone())] {
        let Some(parent) = from.ancestors().skip(1).find(|p| same_file(p, &to)) else { continue };
        let rest = from.strip_prefix(parent).expect("an ancestor is a prefix");
        // `d/../s` starts with `d` but lies beside it.
        if nearest == full && !rest.starts_with("..") && fs::symlink_metadata(src.join(rest)).is_ok() {
            return refuse("the source folder lies inside the destination and would be overwritten");
        }
    }
    Ok(())
}

/// Whether `path` is `folder` or lies in it, under this or any other of its names.
fn inside(path: &Path, folder: &Path) -> bool {
    path.starts_with(folder) || path.ancestors().any(|p| same_file(p, folder))
}

/// `path` without links. Some Windows drivers (RAM disks) can't resolve one; make it absolute at least.
fn real(path: &Path) -> io::Result<PathBuf> {
    fs::canonicalize(path).or_else(|_| std::path::absolute(path))
}

/// Whether two paths lead to the same file or folder (the same path, a link or a hard link).
fn same_file(a: &Path, b: &Path) -> bool {
    matches!((identity(a), identity(b)), (Some(a), Some(b)) if a.id == b.id)
}

struct Identity {
    /// Volume and file number.
    id: (u64, u64),
    /// How many names the file has.
    links: u64,
}

#[cfg(unix)]
fn identity(path: &Path) -> Option<Identity> {
    use std::os::unix::fs::MetadataExt;
    fs::metadata(path).ok().map(|m| Identity { id: (m.dev(), m.ino()), links: m.nlink() })
}

/// Volume and file number of what has this name, also when that is a link.
#[cfg(unix)]
fn name_id(path: &Path) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    fs::symlink_metadata(path).ok().map(|m| (m.dev(), m.ino()))
}

/// Read through a handle that asks for no access to the data.
#[cfg(windows)]
fn identity(path: &Path) -> Option<Identity> {
    open_identity(path, 0)
}

/// Volume and file number of what has this name, also when that is a link.
#[cfg(windows)]
fn name_id(path: &Path) -> Option<(u64, u64)> {
    use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
    open_identity(path, FILE_FLAG_OPEN_REPARSE_POINT).map(|i| i.id)
}

#[cfg(windows)]
fn open_identity(path: &Path, flags: u32) -> Option<Identity> {
    use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, FILE_FLAG_BACKUP_SEMANTICS,
    };
    let file = fs::OpenOptions::new().access_mode(0).custom_flags(FILE_FLAG_BACKUP_SEMANTICS | flags).open(path).ok()?;
    // SAFETY: plain-old-data out struct, zeroed.
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: valid open handle and out pointer.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle() as _, &mut info) } == 0 {
        return None;
    }
    let number = u64::from(info.nFileIndexHigh) << 32 | u64::from(info.nFileIndexLow);
    // Some network filesystems have no file numbers and report 0 for every file.
    (number != 0).then_some(Identity { id: (u64::from(info.dwVolumeSerialNumber), number), links: u64::from(info.nNumberOfLinks) })
}

#[cfg(unix)]
fn inode(m: &fs::Metadata) -> u64 {
    use std::os::unix::fs::MetadataExt;
    m.ino()
}

#[cfg(not(unix))]
fn inode(_: &fs::Metadata) -> u64 {
    u64::MAX
}

#[cfg(unix)]
fn same_volume(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (fs::metadata(a), fs::metadata(b)) {
        (Ok(x), Ok(y)) => x.dev() == y.dev(),
        _ => false,
    }
}

#[cfg(windows)]
fn same_volume(a: &Path, b: &Path) -> bool {
    fn root(p: &Path) -> Option<String> {
        let c = fs::canonicalize(p).ok()?;
        match c.components().next()? {
            std::path::Component::Prefix(pc) => Some(format!("{:?}", pc.kind()).to_lowercase()),
            _ => None,
        }
    }
    let ra = root(a);
    ra.is_some() && ra == root(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refused_file_is_tried_again_only_on_windows() {
        assert_eq!(is_transient(&io::ErrorKind::PermissionDenied.into()), cfg!(windows));
        assert!(is_transient(&io::ErrorKind::TimedOut.into()));
    }
}
