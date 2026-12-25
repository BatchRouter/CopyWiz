use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::Ordering;

use copywiz_core::{Options, Summary};
use same_file::Handle;

pub struct Request {
    pub source: PathBuf,
    pub directory: PathBuf,
    pub name: String,
    pub options: Options,
}

#[derive(Debug)]
pub enum Outcome {
    Copied {
        destination: PathBuf,
        summary: Summary,
    },
    Incomplete(Summary),
    Cancelled,
}

pub fn execute(request: &Request) -> Result<Outcome, String> {
    if cancelled(&request.options) {
        return Ok(Outcome::Cancelled);
    }

    let source_meta = fs::symlink_metadata(&request.source)
        .map_err(|error| format!("Could not open the source: {error}"))?;
    if !source_meta.is_file() && !source_meta.is_dir() {
        return Err("Choose a regular file or folder as the source.".into());
    }
    let source = fs::canonicalize(&request.source)
        .map_err(|error| format!("Could not resolve the source: {error}"))?;
    let directory = fs::canonicalize(&request.directory)
        .map_err(|error| format!("Could not open the destination folder: {error}"))?;
    if !directory.is_dir() {
        return Err("Choose an existing destination folder.".into());
    }
    let name = output_name(request)?;
    let destination = directory.join(name);

    if source_meta.is_dir() {
        let identity = Handle::from_path(&source)
            .map_err(|error| format!("Could not identify the source folder: {error}"))?;
        for parent in directory.ancestors() {
            let ancestor = Handle::from_path(parent)
                .map_err(|error| format!("Could not identify the destination folder: {error}"))?;
            if identity == ancestor {
                return Err("Choose a destination outside the source folder.".into());
            }
        }
    }
    match fs::symlink_metadata(&destination) {
        Ok(_) => {
            return Err(format!(
                "{} already exists. Choose a different name or folder.",
                destination.display()
            ));
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(format!("Could not check the destination path: {error}")),
    }

    let mut builder = tempfile::Builder::new();
    builder.prefix(".copywiz-");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(fs::Permissions::from_mode(0o700));
    }
    let stage = builder.tempdir_in(directory).map_err(|error| {
        format!("Could not create a staging folder at the destination: {error}")
    })?;
    let staged = stage.path().join("copy");
    let result = finish(request, &source, &staged, &destination);
    // What is still staged has to go, read-only folders in it too.
    #[cfg(unix)]
    unlock(&staged);
    let stage_path = stage.path().to_owned();
    if let Err(error) = stage.close() {
        let cleanup = format!(
            "Could not remove the temporary folder {}: {error}",
            stage_path.display()
        );
        return Err(match result {
            Ok(Outcome::Copied { destination, .. }) => {
                format!("Copied to {}. {cleanup}", destination.display())
            }
            Err(message) => format!("{message}\n{cleanup}"),
            _ => cleanup,
        });
    }
    result
}

fn output_name(request: &Request) -> Result<&OsStr, String> {
    let name = if request.name.is_empty() {
        request
            .source
            .file_name()
            .ok_or("Enter a name for the copy.")?
    } else {
        OsStr::new(&request.name)
    };
    if !matches!(Path::new(name).components().next(), Some(Component::Normal(part)) if part == name)
    {
        return Err("Enter a single file or folder name.".into());
    }
    #[cfg(windows)]
    {
        let text = name.to_string_lossy();
        let (stem, _) = text.split_once('.').unwrap_or((&text, ""));
        let stem = stem.trim_end().to_ascii_uppercase();
        let reserved = matches!(
            stem.as_str(),
            "CON" | "NUL" | "AUX" | "PRN" | "CONIN$" | "CONOUT$"
        ) || stem
            .strip_prefix("COM")
            .or_else(|| stem.strip_prefix("LPT"))
            .is_some_and(|number| {
                matches!(
                    number,
                    "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            });
        if reserved
            || text.ends_with(['.', ' '])
            || text
                .chars()
                .any(|c| c.is_control() || "<>:\"/\\|?*".contains(c))
        {
            return Err("Enter a valid Windows file or folder name.".into());
        }
    }
    Ok(name)
}

fn finish(
    request: &Request,
    source: &Path,
    staged: &Path,
    destination: &Path,
) -> Result<Outcome, String> {
    if cancelled(&request.options) {
        return Ok(Outcome::Cancelled);
    }
    let summary = copywiz_core::copy(source, staged, &request.options)
        .map_err(|error| format!("Could not copy the source: {error}"))?;
    if cancelled(&request.options) {
        return Ok(Outcome::Cancelled);
    }
    if !summary.ok() {
        return Ok(Outcome::Incomplete(summary));
    }
    place(staged, destination).map_err(|error| {
        format!(
            "Could not place the copy at {}: {error}",
            destination.display()
        )
    })?;
    Ok(Outcome::Copied {
        destination: destination.to_owned(),
        summary,
    })
}

/// A folder can only move to another folder while its owner may write in it, so a read-only
/// one gets that right for the move.
fn place(staged: &Path, destination: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let meta = fs::symlink_metadata(staged)?;
        let mode = meta.permissions().mode();
        if meta.is_dir() && mode & 0o200 == 0 {
            fs::set_permissions(staged, fs::Permissions::from_mode(mode | 0o200))?;
            publish(staged, destination)?;
            return fs::set_permissions(destination, meta.permissions());
        }
    }
    publish(staged, destination)
}

/// Let the owner list and empty `folder` and all folders in it.
#[cfg(unix)]
fn unlock(folder: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let Ok(meta) = fs::symlink_metadata(folder) else {
        return;
    };
    if !meta.is_dir() {
        return;
    }
    let mode = meta.permissions().mode();
    let _ = fs::set_permissions(folder, fs::Permissions::from_mode(mode | 0o700));
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        unlock(&entry.path());
    }
}

fn cancelled(options: &Options) -> bool {
    let flag = options.cancel.as_ref();
    let live = options.live.as_ref();
    flag.is_some_and(|flag| flag.load(Ordering::Relaxed))
        || live.is_some_and(|live| live.is_stopped())
}

/// Promote the staged copy on the same filesystem. The kernel checks for an existing
/// name during the rename so a file that appears during a copy cannot be replaced.
#[cfg(unix)]
fn publish(source: &Path, destination: &Path) -> io::Result<()> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let source = CString::new(source.as_os_str().as_bytes())?;
    let destination = CString::new(destination.as_os_str().as_bytes())?;
    // Both strings are owned and NUL-terminated for the duration of the OS call.
    #[cfg(target_os = "linux")]
    let result = unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            source.as_ptr(),
            libc::AT_FDCWD,
            destination.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    #[cfg(target_os = "macos")]
    let result =
        unsafe { libc::renamex_np(source.as_ptr(), destination.as_ptr(), libc::RENAME_EXCL) };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(windows)]
fn publish(source: &Path, destination: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::MoveFileExW;
    let source: Vec<u16> = source.as_os_str().encode_wide().chain([0]).collect();
    let destination: Vec<u16> = destination.as_os_str().encode_wide().chain([0]).collect();
    // Both strings remain valid during the call. Zero flags disallow replacement or cross-volume copying.
    if unsafe { MoveFileExW(source.as_ptr(), destination.as_ptr(), 0) } != 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{atomic::AtomicBool, Arc};

    fn fixture() -> (tempfile::TempDir, Request) {
        let area = tempfile::tempdir().unwrap();
        let source = area.path().join("source");
        let directory = area.path().join("destination");
        fs::create_dir(&directory).unwrap();
        (
            area,
            Request {
                source,
                directory,
                name: String::new(),
                options: Options {
                    verify: true,
                    ..Options::default()
                },
            },
        )
    }

    #[test]
    fn file_and_tree_are_copied_and_verified() {
        let (_area, mut request) = fixture();
        fs::write(&request.source, b"single file").unwrap();
        request.name = "renamed".into();
        let Outcome::Copied {
            destination,
            summary,
        } = execute(&request).unwrap()
        else {
            panic!("copy failed")
        };
        assert_eq!(fs::read(destination).unwrap(), b"single file");
        assert_eq!(summary.verified_files, 1);
        fs::remove_file(&request.source).unwrap();
        fs::create_dir(&request.source).unwrap();
        fs::create_dir(request.source.join("empty")).unwrap();
        fs::write(request.source.join("file"), b"tree").unwrap();
        request.name.clear();
        let Outcome::Copied {
            destination,
            summary,
        } = execute(&request).unwrap()
        else {
            panic!("copy failed")
        };
        assert_eq!(summary.verified_files, 1);
        assert!(destination.join("empty").is_dir());
        assert_eq!(fs::read(destination.join("file")).unwrap(), b"tree");
    }

    #[cfg(unix)]
    #[test]
    fn a_read_only_folder_is_copied_and_nothing_stays_behind() {
        use std::os::unix::fs::PermissionsExt;
        let (_area, request) = fixture();
        let set = |path: &Path, mode| {
            fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
        };
        let inner = request.source.join("inner");
        fs::create_dir_all(&inner).unwrap();
        fs::write(inner.join("file"), b"payload").unwrap();
        set(&inner, 0o555);
        set(&request.source, 0o555);
        let Outcome::Copied { destination, .. } = execute(&request).unwrap() else {
            panic!("copy failed")
        };
        for folder in [&destination, &destination.join("inner")] {
            let mode = fs::metadata(folder).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o555);
        }
        assert_eq!(fs::read_dir(&request.directory).unwrap().count(), 1);
        for folder in [&request.source, &inner, &destination] {
            set(folder, 0o755);
        }
        set(&destination.join("inner"), 0o755);
    }

    #[test]
    fn rejects_existing_destination_and_folder_inside_source() {
        let (_area, mut request) = fixture();
        fs::create_dir(&request.source).unwrap();
        let existing = request.directory.join("source");
        fs::create_dir(&existing).unwrap();
        fs::write(existing.join("keep"), b"original").unwrap();
        assert!(execute(&request).unwrap_err().contains("already exists"));
        assert_eq!(fs::read(existing.join("keep")).unwrap(), b"original");
        request.directory = request.source.clone();
        assert!(execute(&request)
            .unwrap_err()
            .contains("outside the source"));
    }

    #[test]
    fn output_name_cannot_escape_the_selected_folder() {
        let (_area, mut request) = fixture();
        for invalid in [".", "..", "../escape", "folder/name", "name/"] {
            request.name = invalid.into();
            assert!(output_name(&request).is_err(), "accepted {invalid}");
        }
        #[cfg(windows)]
        for invalid in ["C:other", "copy:stream", "NUL.txt", "a."] {
            request.name = invalid.into();
            assert!(output_name(&request).is_err(), "accepted {invalid}");
        }
    }

    #[test]
    fn leaves_late_destination_untouched() {
        let (_area, mut request) = fixture();
        fs::write(&request.source, b"payload").unwrap();
        let destination = request.directory.join("source");
        let late = destination.clone();
        request.options.progress = Some(Arc::new(move |_| fs::write(&late, b"keep").unwrap()));
        assert!(execute(&request).is_err());
        assert_eq!(fs::read(destination).unwrap(), b"keep");
        assert_eq!(fs::read_dir(&request.directory).unwrap().count(), 1);
    }

    #[test]
    fn cancellation_discards_staged_output() {
        let (_area, mut request) = fixture();
        fs::write(&request.source, b"payload").unwrap();
        let flag = Arc::new(AtomicBool::new(false));
        request.options.cancel = Some(flag.clone());
        request.options.progress = Some(Arc::new(move |_| flag.store(true, Ordering::Relaxed)));
        assert!(matches!(execute(&request).unwrap(), Outcome::Cancelled));
        assert_eq!(fs::read_dir(&request.directory).unwrap().count(), 0);
    }
}
