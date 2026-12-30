//! Additive sync of one folder into another: new files are added and changed files replaced,
//! and nothing in the destination is removed. This module decides what to copy; the files are
//! then written by the same code as a normal copy.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;

use rayon::prelude::*;

use crate::prim::{self, Digest};
use crate::{medium, plan, FileError, FileJob, Options, Shared};

const MAX_REPORTED_CHANGES: usize = 100;

#[derive(Debug)]
pub struct SyncChange {
    pub action: &'static str,
    /// Relative to the destination folder.
    pub path: PathBuf,
}

#[derive(Debug, Default)]
pub struct SyncSummary {
    pub dry_run: bool,
    /// Everything was looked at without an error. Nothing is written otherwise.
    pub plan_complete: bool,
    pub files_total: u64,
    pub files_unchanged: u64,
    pub files_to_copy: u64,
    pub files_to_update: u64,
    pub dirs_to_create: u64,
    pub files_copied: u64,
    pub dirs_created: u64,
    pub bytes_copied: u64,
    pub verified_files: u64,
    pub verify_mismatches: u64,
    /// Links and special files in the source.
    pub skipped: u64,
    /// The first 100 planned files.
    pub changes: Vec<SyncChange>,
    pub changes_truncated: bool,
    /// Counts of things that could not be preserved.
    pub dropped: BTreeMap<String, u64>,
    /// First 1000 errors.
    pub errors: Vec<FileError>,
    pub errors_total: u64,
}

impl SyncSummary {
    pub fn ok(&self) -> bool {
        self.errors_total == 0
    }

    fn error(&mut self, path: &Path, op: &'static str, message: impl ToString) {
        self.errors_total += 1;
        if self.errors.len() < 1000 {
            self.errors.push(FileError {
                path: path.display().to_string(),
                op,
                message: message.to_string(),
            });
        }
    }
}

#[derive(Default)]
struct Plan {
    /// Missing folders, parents first. Those above the destination folder have no source.
    dirs: Vec<(PathBuf, Option<fs::Metadata>)>,
    files: Vec<FileJob>,
}

/// Copy new and changed files from the folder `src` into the folder `dst`. Files that exist only in
/// `dst` stay. A destination file is replaced only when its contents differ, or, without
/// `opts.verify`, when its size differs: files with equal size and modification time are taken as
/// equal, and with another time their contents are compared. Each file is written beside its name
/// and moved there when complete. With `dry_run` nothing is written.
pub fn sync(src: &Path, dst: &Path, dry_run: bool, opts: &Options) -> SyncSummary {
    let mut summary = SyncSummary {
        dry_run,
        ..SyncSummary::default()
    };
    let (from, to) = match folders(src, dst) {
        Ok(folders) => folders,
        Err((path, e)) => {
            summary.error(&path, "prepare", e);
            return summary;
        }
    };
    let plan = plan(&from, &to, opts, &mut summary);
    summary.dirs_to_create = plan.dirs.len() as u64;
    summary.files_to_copy = plan.files.len() as u64;
    summary.plan_complete = summary.errors_total == 0;
    summary.changes_truncated = plan.files.len() > MAX_REPORTED_CHANGES;
    summary.changes = plan
        .files
        .iter()
        .take(MAX_REPORTED_CHANGES)
        .map(|job| SyncChange {
            action: if job.old.is_some() {
                "update"
            } else {
                "create"
            },
            path: job
                .dst
                .strip_prefix(&to)
                .expect("planned files are under the destination")
                .to_owned(),
        })
        .collect();
    if summary.plan_complete && !dry_run {
        if let Err(e) = apply(&from, &to, plan, opts, &mut summary) {
            summary.error(&to, "copy", e);
        }
    }
    summary
}

/// The two folders without links in their paths, when one can be synced into the other.
fn folders(src: &Path, dst: &Path) -> Result<(PathBuf, PathBuf), (PathBuf, io::Error)> {
    let at = |path: &Path| {
        let path = path.to_path_buf();
        move |e| (path, e)
    };
    // As for a copy, a link to a folder is not a source.
    let meta = fs::symlink_metadata(src).map_err(at(src))?;
    if !meta.is_dir() {
        return Err(at(src)(io::Error::other(
            "the source of a sync is a folder: name the folder itself, not a file or a link",
        )));
    }
    let from = crate::real(src).map_err(at(src))?;
    let to = resolve(dst).map_err(at(dst))?;
    if crate::inside(&to, &from) || crate::inside(&from, &to) {
        return Err(at(dst)(io::Error::other(
            "the source and destination folders overlap",
        )));
    }
    Ok((from, to))
}

/// Where `dst` really is, also while some of its folders do not exist. A link the caller named is
/// followed, as by a copy.
fn resolve(dst: &Path) -> io::Result<PathBuf> {
    let full = std::path::absolute(dst)?;
    for ancestor in full.ancestors() {
        match fs::symlink_metadata(ancestor) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
            Ok(_) => {}
        }
        // Fails for a link to nothing.
        if !fs::metadata(ancestor)?.is_dir() {
            return Err(io::Error::other("the destination is not a folder"));
        }
        let rest = full
            .strip_prefix(ancestor)
            .expect("an ancestor is a prefix");
        if rest
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
        {
            return Err(io::Error::other(
                "the destination path goes up from a folder that does not exist",
            ));
        }
        let mut to = crate::real(ancestor)?;
        to.extend(rest.components());
        return Ok(to);
    }
    Err(io::Error::other(
        "the destination has no existing parent folder",
    ))
}

// A second reference to a single-link file is always a conflict. For a hard
// link, keep every spelling already matched to this file, even when other
// names for the same file occur between the two conflicting entries.
fn destination_name(file: &crate::Identity, rel: &Path) -> ((u64, u64), String) {
    let name = if file.links == 1 {
        String::new()
    } else {
        rel.to_string_lossy().to_lowercase()
    };
    (file.id, name)
}

fn plan(from: &Path, to: &Path, opts: &Options, summary: &mut SyncSummary) -> Plan {
    let mut plan = Plan::default();
    let mut missing: Vec<_> = to
        .ancestors()
        .take_while(|p| fs::symlink_metadata(p).is_err())
        .collect();
    missing.reverse();
    for dir in missing {
        let meta = if dir == to {
            fs::metadata(from).ok()
        } else {
            None
        };
        plan.dirs.push((dir.to_path_buf(), meta));
    }
    // Destination files already matched to a source name, to find two names that lead to one file.
    let mut matched = HashSet::new();
    let mut twice: HashSet<(u64, u64)> = HashSet::new();

    let mut entries = walkdir::WalkDir::new(from)
        .min_depth(1)
        .sort_by_file_name()
        .into_iter();
    while let Some(entry) = entries.next() {
        if opts.cancelled() {
            summary.error(from, "scan", "the sync was cancelled");
            break;
        }
        let entry = match entry {
            Ok(entry) => entry,
            Err(e) => {
                summary.error(e.path().unwrap_or(from), "scan", &e);
                continue;
            }
        };
        let kind = entry.file_type();
        if !kind.is_dir() && !kind.is_file() {
            summary.skipped += 1;
            continue;
        }
        let rel = entry
            .path()
            .strip_prefix(from)
            .expect("walkdir stays under its root");
        let target = to.join(rel);
        let found = entry
            .metadata()
            .map_err(io::Error::from)
            .and_then(|meta| Ok((meta, crate::look(&target)?)));
        let (meta, old) = match found {
            // A folder where a file goes, a file where a folder goes, a link or a device.
            Ok((meta, Some(old)))
                if old.is_symlink()
                    || old.is_dir() != meta.is_dir()
                    || !(old.is_dir() || old.is_file()) =>
            {
                summary.error(&target, "inspect", "a link or something of another kind has this name in the destination, and a sync does not replace it");
                if kind.is_dir() {
                    entries.skip_current_dir();
                }
                continue;
            }
            Ok(found) => found,
            Err(e) => {
                summary.error(&target, "inspect", e);
                if kind.is_dir() {
                    entries.skip_current_dir();
                }
                continue;
            }
        };
        if meta.is_dir() {
            if old.is_none() {
                plan.dirs.push((target, Some(meta)));
            }
            continue;
        }

        summary.files_total += 1;
        if old.is_some() {
            if let Some(file) = crate::identity(&target) {
                if !matched.insert(destination_name(&file, rel)) {
                    twice.insert(file.id);
                    summary.error(entry.path(), "inspect", "two source names lead to one destination file, which may not tell upper and lower case apart");
                    continue;
                }
            }
        }
        let job = FileJob {
            src: entry.path().to_path_buf(),
            dst: target,
            size: meta.len(),
            meta,
            key: 0,
            old,
        };
        match unchanged(&job, opts) {
            Ok(true) => summary.files_unchanged += 1,
            Ok(false) => plan.files.push(job),
            Err(e) => summary.error(&job.dst, "compare", e),
        }
    }
    plan.files.retain(|job| {
        job.old.is_none() || !crate::identity(&job.dst).is_some_and(|file| twice.contains(&file.id))
    });
    summary.files_to_update = plan.files.iter().filter(|job| job.old.is_some()).count() as u64;
    plan
}

/// Whether the destination file can stay. Times differ between file systems that round them
/// differently, so another time alone is no reason to replace a file: the contents decide.
fn unchanged(job: &FileJob, opts: &Options) -> io::Result<bool> {
    let Some(old) = &job.old else {
        return Ok(false);
    };
    if old.len() != job.size {
        return Ok(false);
    }
    if !opts.verify && old.modified()? == job.meta.modified()? {
        return Ok(true);
    }
    let whole = Digest::Whole(blake3::hash(b""));
    let digest = |path: &Path| prim::hash_like(path, job.size, opts.chunk_size, &whole);
    Ok(digest(&job.src)? == digest(&job.dst)?)
}

fn apply(
    from: &Path,
    to: &Path,
    plan: Plan,
    opts: &Options,
    summary: &mut SyncSummary,
) -> io::Result<()> {
    let mut made = Vec::new();
    for (dir, meta) in plan.dirs {
        let created = match &meta {
            Some(meta) => crate::create_dir(&dir, meta, opts),
            None => fs::create_dir(&dir),
        };
        match created {
            Ok(()) => {
                summary.dirs_created += 1;
                made.push((dir, meta));
            }
            // Made by someone else meanwhile. Each file checks its path again before it is written.
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists && dir.is_dir() => {}
            Err(e) => summary.error(&dir, "mkdir", e),
        }
    }

    let src_medium = medium::detect(from);
    let dst_medium = medium::detect(to);
    let threads = match opts.threads {
        0 => plan::auto_threads(
            src_medium,
            dst_medium,
            std::thread::available_parallelism().map_or(4, |n| n.get()),
        ),
        n => n,
    };
    let mut shared = Shared::new(opts, src_medium, dst_medium, crate::same_volume(from, to));
    shared.additive = Some(to.to_path_buf());
    shared.files_total = (plan.files.len() as u64).into();
    shared.bytes_total = plan.files.iter().map(|f| f.size).sum::<u64>().into();
    plan.files.iter().for_each(|job| opts.found(job));
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .build()
        .map_err(io::Error::other)?;
    pool.install(|| {
        plan.files
            .par_iter()
            .for_each(|job| crate::work(&shared, job))
    });
    shared.lock_again();
    // Deepest first: the rights of a parent may close it.
    for (dir, meta) in made.iter().rev() {
        if let Some(meta) = meta {
            shared.finish_dir(dir, meta);
        }
    }

    summary.files_copied = shared.files_done.load(Relaxed) - shared.failed.load(Relaxed);
    summary.bytes_copied = shared.bytes_done.load(Relaxed);
    summary.verified_files = shared.verified.load(Relaxed);
    summary.verify_mismatches = shared.mismatches.load(Relaxed);
    summary.dropped = shared.dropped.into_inner().unwrap();
    let (errors, total) = shared.errors.into_inner().unwrap();
    summary.errors.extend(errors);
    summary.errors_total += total;
    if opts.cancelled() {
        summary.error(to, "copy", "the sync was cancelled");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interleaved_hard_links_do_not_hide_a_collision() {
        let file = crate::Identity {
            id: (1, 2),
            links: 2,
        };
        let mut matched = HashSet::new();
        for name in ["A", "B"] {
            assert!(matched.insert(destination_name(&file, Path::new(name))));
        }
        assert!(!matched.insert(destination_name(&file, Path::new("a"))));
    }

    #[cfg(windows)]
    #[test]
    fn publishing_a_sync_rejects_embedded_nuls_without_moving_the_prefix() {
        let root = tempfile::tempdir().unwrap();
        let staged = root.path().join("staged");
        let target = root.path().join("target");
        fs::write(&staged, "ours").unwrap();
        for (from, to) in [
            (root.path().join("staged\0suffix"), target.clone()),
            (staged.clone(), root.path().join("target\0suffix")),
        ] {
            let error = crate::take_free_name(&from, &to).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
            assert_eq!(fs::read(&staged).unwrap(), b"ours");
            assert!(!target.try_exists().unwrap());
        }
    }

    #[test]
    fn two_new_jobs_cannot_replace_each_other_even_without_a_case_sensitive_source() {
        let root = tempfile::tempdir().unwrap();
        let from = root.path().join("from");
        let to = root.path().join("to");
        fs::create_dir(&from).unwrap();
        fs::create_dir(&to).unwrap();
        fs::write(from.join("first"), "one").unwrap();
        fs::write(from.join("second"), "two").unwrap();
        let opts = Options {
            verify: true,
            threads: 2,
            ..Options::default()
        };
        let mut summary = SyncSummary::default();
        let mut jobs = plan(&from, &to, &opts, &mut summary);
        assert!(summary.ok());
        assert_eq!(jobs.files.len(), 2);
        // Model the two names landing on one path on every filesystem.
        jobs.files[0].dst = to.join("name");
        jobs.files[1].dst = to.join("name");
        apply(&from, &to, jobs, &opts, &mut summary).unwrap();
        assert_eq!((summary.files_copied, summary.errors_total), (1, 1));
        assert!(matches!(
            fs::read_to_string(to.join("name")).unwrap().as_str(),
            "one" | "two"
        ));
        assert_eq!(fs::read_dir(&to).unwrap().count(), 1);
    }
}
