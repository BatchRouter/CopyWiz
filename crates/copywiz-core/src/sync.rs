use std::fs::{self, File, Metadata};
use std::io;
use std::path::{Component, Path, PathBuf};

use crate::{meta, FileError};

const MAX_REPORTED_CHANGES: usize = 100;

#[derive(Debug)]
pub struct SyncChange {
    pub action: &'static str,
    pub path: PathBuf,
}

#[derive(Debug, Default)]
pub struct SyncSummary {
    pub dry_run: bool,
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
    pub skipped: u64,
    pub changes: Vec<SyncChange>,
    pub changes_truncated: bool,
    pub errors: Vec<FileError>,
}

impl SyncSummary {
    pub fn ok(&self) -> bool {
        self.errors.is_empty()
    }
}

struct Change {
    source: PathBuf,
    destination: PathBuf,
    source_metadata: Metadata,
    destination_metadata: Option<Metadata>,
}

#[derive(Default)]
struct Plan {
    directories: Vec<PathBuf>,
    files: Vec<Change>,
}

/// Copy new and changed files from one directory into another, retaining destination-only entries.
/// With verification, check equal-sized candidates by content and verify each staged file.
pub fn sync(src: &Path, dst: &Path, dry_run: bool, verify: bool) -> SyncSummary {
    let mut summary = SyncSummary {
        dry_run,
        ..SyncSummary::default()
    };
    if let Err(error) = run(src, dst, verify, &mut summary) {
        summary.errors.push(error);
    }
    summary
}

fn run(src: &Path, dst: &Path, verify: bool, summary: &mut SyncSummary) -> Result<(), FileError> {
    let error = |path: &Path, op, cause: io::Error| FileError {
        path: path.display().to_string(),
        op,
        message: cause.to_string(),
    };
    let source = fs::symlink_metadata(src)
        .and_then(|metadata| {
            require_directory(&metadata)?;
            fs::canonicalize(src)
        })
        .map_err(|cause| error(src, "source", cause))?;
    let destination =
        validate_overlap(&source, dst, true).map_err(|cause| error(dst, "destination", cause))?;
    if let Some(metadata) =
        optional_metadata(dst).map_err(|cause| error(dst, "destination", cause))?
    {
        require_directory(&metadata).map_err(|cause| error(dst, "destination", cause))?;
    }
    let mut plan = Plan {
        directories: missing_directories(&destination)
            .map_err(|cause| error(dst, "destination", cause))?,
        ..Plan::default()
    };

    let mut entries = walkdir::WalkDir::new(&source)
        .min_depth(1)
        .sort_by_file_name()
        .into_iter();
    while let Some(entry) = entries.next() {
        let entry = entry.map_err(|cause| {
            error(
                cause.path().unwrap_or(&source),
                "scan",
                io::Error::other(cause.to_string()),
            )
        })?;
        let path = entry.path();
        let metadata = fs::symlink_metadata(path).map_err(|cause| error(path, "scan", cause))?;
        if is_link(&metadata) || !(metadata.is_dir() || metadata.is_file()) {
            if entry.file_type().is_dir() {
                entries.skip_current_dir();
            }
            summary.skipped += 1;
            continue;
        }
        let relative = path
            .strip_prefix(&source)
            .expect("walkdir stays under its root");
        let target = destination.join(relative);
        let existing =
            optional_metadata(&target).map_err(|cause| error(&target, "inspect", cause))?;
        if metadata.is_dir() {
            if let Some(existing) = existing {
                require_directory(&existing).map_err(|cause| error(&target, "inspect", cause))?;
            } else {
                plan.directories.push(target);
            }
            continue;
        }

        summary.files_total += 1;
        if let Some(existing) = &existing {
            require_file(existing).map_err(|cause| error(&target, "inspect", cause))?;
            if matches_file(path, &metadata, &target, existing, verify)
                .map_err(|cause| error(&target, "compare", cause))?
            {
                summary.files_unchanged += 1;
                continue;
            }
            summary.files_to_update += 1;
        }
        plan.files.push(Change {
            source: path.to_owned(),
            destination: target,
            source_metadata: metadata,
            destination_metadata: existing,
        });
    }

    summary.dirs_to_create = plan.directories.len() as u64;
    summary.files_to_copy = plan.files.len() as u64;
    summary.plan_complete = true;
    summary.changes_truncated = plan.files.len() > MAX_REPORTED_CHANGES;
    for change in plan.files.iter().take(MAX_REPORTED_CHANGES) {
        summary.changes.push(SyncChange {
            action: if change.destination_metadata.is_some() {
                "update"
            } else {
                "create"
            },
            path: change
                .destination
                .strip_prefix(&destination)
                .expect("planned files are under destination")
                .to_owned(),
        });
    }
    if summary.dry_run {
        return Ok(());
    }

    for path in plan.directories {
        let parent = path.parent().expect("created directories have parents");
        missing_directories(parent)
            .and_then(|missing| {
                if missing.is_empty() {
                    fs::create_dir(&path)
                } else {
                    Err(io::Error::other(
                        "destination parent disappeared during sync",
                    ))
                }
            })
            .map_err(|cause| error(&path, "mkdir", cause))?;
        summary.dirs_created += 1;
    }
    for change in plan.files {
        apply_change(&change, verify, summary)
            .map_err(|cause| error(&change.destination, "copy", cause))?;
    }
    Ok(())
}

fn apply_change(change: &Change, verify: bool, summary: &mut SyncSummary) -> io::Result<()> {
    let parent = change
        .destination
        .parent()
        .expect("destination file has a parent");
    if !missing_directories(parent)?.is_empty() {
        return Err(io::Error::other(
            "destination parent disappeared during sync",
        ));
    }
    let current_source = fs::symlink_metadata(&change.source)?;
    require_file(&current_source)?;
    if !same_snapshot(&current_source, &change.source_metadata)? {
        return Err(io::Error::other("source changed after planning"));
    }
    // Stage on the same filesystem. An incomplete or unverifiable copy never replaces the target.
    let staged = tempfile::Builder::new()
        .prefix(".copywiz-")
        .tempfile_in(parent)?;
    let bytes = fs::copy(&change.source, staged.path())?;
    if verify {
        if !matches_file(
            &change.source,
            &current_source,
            staged.path(),
            &staged.as_file().metadata()?,
            true,
        )? {
            summary.verify_mismatches += 1;
            return Err(io::Error::other("BLAKE3 mismatch after copy"));
        }
        summary.verified_files += 1;
    }
    let after_copy = fs::symlink_metadata(&change.source)?;
    require_file(&after_copy)?;
    if bytes != current_source.len() || !same_snapshot(&after_copy, &current_source)? {
        return Err(io::Error::other("source changed while copying"));
    }
    meta::apply_handle(staged.as_file(), &current_source, true, true)?;

    if let Some(expected) = &change.destination_metadata {
        let current = fs::symlink_metadata(&change.destination)?;
        require_file(&current)?;
        if !same_snapshot(&current, expected)? {
            return Err(io::Error::other("destination changed after planning"));
        }
        staged
            .persist(&change.destination)
            .map_err(|error| error.error)?;
    } else {
        staged
            .persist_noclobber(&change.destination)
            .map_err(|error| error.error)?;
    }
    summary.files_copied += 1;
    summary.bytes_copied += bytes;
    Ok(())
}

fn matches_file(
    source: &Path,
    source_metadata: &Metadata,
    destination: &Path,
    destination_metadata: &Metadata,
    verify: bool,
) -> io::Result<bool> {
    if source_metadata.len() != destination_metadata.len() {
        return Ok(false);
    }
    if verify {
        Ok(digest(source)? == digest(destination)?)
    } else {
        same_snapshot(source_metadata, destination_metadata)
    }
}

fn digest(path: &Path) -> io::Result<blake3::Hash> {
    let mut hasher = blake3::Hasher::new();
    hasher.update_reader(File::open(path)?)?;
    Ok(hasher.finalize())
}

fn same_snapshot(left: &Metadata, right: &Metadata) -> io::Result<bool> {
    Ok(left.len() == right.len() && left.modified()? == right.modified()?)
}

fn optional_metadata(path: &Path) -> io::Result<Option<Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => Ok(Some(metadata)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn require_directory(metadata: &Metadata) -> io::Result<()> {
    if metadata.is_dir() && !is_link(metadata) {
        Ok(())
    } else {
        Err(io::Error::other(
            "expected a directory without a symbolic link or reparse point",
        ))
    }
}

fn require_file(metadata: &Metadata) -> io::Result<()> {
    if metadata.is_file() && !is_link(metadata) {
        Ok(())
    } else {
        Err(io::Error::other(
            "expected a regular file without a symbolic link or reparse point",
        ))
    }
}

fn is_link(metadata: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    {
        metadata.is_symlink()
    }
}

fn missing_directories(path: &Path) -> io::Result<Vec<PathBuf>> {
    let ancestors: Vec<_> = path.ancestors().collect();
    let mut missing = Vec::new();
    for ancestor in ancestors.into_iter().rev() {
        match optional_metadata(ancestor)? {
            Some(metadata) => require_directory(&metadata)?,
            None => missing.push(ancestor.to_owned()),
        }
    }
    Ok(missing)
}

/// Resolve the existing portion of a destination, including aliases, before creating anything.
pub(crate) fn validate_overlap(
    src: &Path,
    dst: &Path,
    either_direction: bool,
) -> io::Result<PathBuf> {
    let source = src.canonicalize()?;
    let absolute = std::path::absolute(dst)?;
    for ancestor in absolute.ancestors() {
        match ancestor.canonicalize() {
            Ok(mut destination) => {
                for component in absolute
                    .strip_prefix(ancestor)
                    .expect("ancestor is a prefix")
                    .components()
                {
                    match component {
                        Component::ParentDir => {
                            destination.pop();
                        }
                        component => destination.push(component),
                    }
                }
                if destination.starts_with(&source)
                    || (either_direction && source.starts_with(&destination))
                {
                    return Err(io::Error::other(
                        "source and destination directories overlap",
                    ));
                }
                return Ok(destination);
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => (),
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::other("destination has no existing ancestor"))
}
