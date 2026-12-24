//! Metadata preservation, and the honest list of what this version does not preserve.

use std::fs::{self, FileTimes, Metadata, OpenOptions};
use std::io;
use std::path::Path;

/// Same as [`apply`], on a handle we already hold: saves a reopen per file.
/// Windows: one SetFileInformationByHandle(FileBasicInfo) sets all three times *and* the
/// attributes (read-only, hidden, system, archive...).
#[cfg(windows)]
pub fn apply_handle(dst: &fs::File, src: &Metadata, times: bool, perms: bool) -> io::Result<()> {
    use std::os::windows::fs::MetadataExt;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FileBasicInfo, SetFileInformationByHandle, FILE_BASIC_INFO,
    };
    if !times && !perms {
        return Ok(());
    }
    // 0 = "leave unchanged" for every field.
    let info = FILE_BASIC_INFO {
        CreationTime: if times { src.creation_time() as i64 } else { 0 },
        LastAccessTime: if times {
            src.last_access_time() as i64
        } else {
            0
        },
        LastWriteTime: if times {
            src.last_write_time() as i64
        } else {
            0
        },
        ChangeTime: 0,
        FileAttributes: if perms {
            settable_attributes(src.file_attributes())
        } else {
            0
        },
    };
    // SAFETY: valid open handle with write access; info is a properly sized FILE_BASIC_INFO.
    let ok = unsafe {
        SetFileInformationByHandle(
            dst.as_raw_handle() as _,
            FileBasicInfo,
            (&info as *const FILE_BASIC_INFO).cast(),
            std::mem::size_of::<FILE_BASIC_INFO>() as u32,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// The attributes SetFileInformationByHandle may set: read-only, hidden, system, archive,
/// temporary, offline, not-content-indexed. (Directory, compressed, sparse, encrypted and
/// reparse-point bits are not settable this way.) An empty set must be sent as
/// FILE_ATTRIBUTE_NORMAL, because 0 means "leave unchanged".
#[cfg(windows)]
fn settable_attributes(attrs: u32) -> u32 {
    const SETTABLE: u32 = 0x1 | 0x2 | 0x4 | 0x20 | 0x100 | 0x1000 | 0x2000;
    match attrs & SETTABLE {
        0 => 0x80,
        a => a,
    }
}

#[cfg(all(test, windows))]
mod tests {
    #[test]
    fn attributes_keep_readonly_and_hidden() {
        assert_eq!(super::settable_attributes(0x1), 0x1);
        assert_eq!(super::settable_attributes(0x1 | 0x2 | 0x20), 0x23);
        assert_eq!(super::settable_attributes(0x0), 0x80);
        assert_eq!(super::settable_attributes(0x80), 0x80);
        assert_eq!(super::settable_attributes(0x10 | 0x800), 0x80); // directory + compressed: not settable
    }
}

/// Same as [`apply`], on a handle we already hold: saves a reopen per file.
#[cfg(not(windows))]
pub fn apply_handle(dst: &fs::File, src: &Metadata, times: bool, perms: bool) -> io::Result<()> {
    if times {
        dst.set_times(file_times(src))?;
    }
    if perms {
        dst.set_permissions(copied_permissions(src))?;
    }
    Ok(())
}

/// Whether a file runs as its owner or group. Those bits are not copied: the copy can end up with
/// another owner (only root may give files away), and would then run with that user's rights.
#[cfg(unix)]
pub fn has_setid(src: &Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    src.is_file() && src.mode() & 0o6000 != 0
}

#[cfg(not(unix))]
pub fn has_setid(_src: &Metadata) -> bool {
    false
}

fn copied_permissions(src: &Metadata) -> fs::Permissions {
    #[allow(unused_mut)]
    let mut permissions = src.permissions();
    #[cfg(unix)]
    if has_setid(src) {
        use std::os::unix::fs::PermissionsExt;
        permissions.set_mode(permissions.mode() & !0o6000);
    }
    permissions
}

fn file_times(src: &Metadata) -> FileTimes {
    let mut t = FileTimes::new();
    if let Ok(m) = src.modified() {
        t = t.set_modified(m);
    }
    if let Ok(a) = src.accessed() {
        t = t.set_accessed(a);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::FileTimesExt;
        if let Ok(c) = src.created() {
            t = t.set_created(c);
        }
    }
    #[cfg(target_os = "macos")]
    {
        use std::os::macos::fs::FileTimesExt;
        if let Ok(c) = src.created() {
            t = t.set_created(c);
        }
    }
    t
}

/// Copy timestamps (and permissions) from `src` onto an already-written `dst`.
pub fn apply(dst: &Path, src: &Metadata, times: bool, perms: bool) -> io::Result<()> {
    if times {
        open_for_attrs(dst, src.is_dir())?.set_times(file_times(src))?;
    }
    // Permissions last: a read-only flag would block the timestamp write above.
    if perms {
        fs::set_permissions(dst, copied_permissions(src))?;
    }
    Ok(())
}

#[cfg(windows)]
fn open_for_attrs(path: &Path, is_dir: bool) -> io::Result<fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_WRITE_ATTRIBUTES: u32 = 0x0100;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    let mut o = OpenOptions::new();
    o.access_mode(FILE_WRITE_ATTRIBUTES);
    if is_dir {
        o.custom_flags(FILE_FLAG_BACKUP_SEMANTICS);
    }
    o.open(path)
}

#[cfg(unix)]
fn open_for_attrs(path: &Path, _is_dir: bool) -> io::Result<fs::File> {
    // futimens works on a read-only descriptor when we own the file.
    OpenOptions::new().read(true).open(path)
}

/// Try to copy owner/group. Only root may give files away, so failure is expected and counted.
#[cfg(unix)]
pub fn apply_owner(dst: &Path, src: &Metadata) -> io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    std::os::unix::fs::lchown(dst, Some(src.uid()), Some(src.gid()))
}

/// Things v0.1 does not carry across, reported with every run so nobody mistakes "done" for "identical".
pub fn limitations() -> Vec<String> {
    let mut v = vec![
        "ACLs / security descriptors are not copied (destination inherits its parent's)"
            .to_string(),
        "sparse files may be written out in full and take more room on the destination".to_string(),
    ];
    if cfg!(windows) {
        v.push("NTFS alternate data streams are kept only by the os_copy strategy".into());
        v.push("hard links are not detected on Windows; each link becomes a separate file".into());
        v.push("owner is not copied on Windows".into());
    } else {
        v.push("extended attributes (xattrs) are not copied".into());
    }
    if cfg!(target_os = "macos") {
        v.push("resource forks / Finder info are kept only by the os_copy strategy".into());
    }
    v
}
