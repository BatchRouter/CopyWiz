//! Where a file sits on its disk, as one sortable number, so a spinning source disk can be read
//! front to back instead of seeking back and forth.
//!
//! - Unix: the inode number (free: it is already in the metadata). On ext4/XFS inodes of files
//!   created together sit together, and their data usually follows. FIEMAP would be closer to the
//!   truth (fclones measured it at >10x over size order on an HDD) but costs an open per file.
//! - Windows: the NTFS file ID, whose low 48 bits are the MFT record number. It comes from the
//!   directory listing itself (`FileIdBothDirectoryInfo`), so no file is opened. Files smaller
//!   than about 900 bytes live inside their MFT record, so for them this *is* the data position.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::Path;

/// File name -> disk key for every entry of one directory. Empty on error (callers then keep
/// walk order for that folder, which is never wrong, only slower).
#[cfg(windows)]
pub fn dir_keys(dir: &Path) -> HashMap<OsString, u64> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FileIdBothDirectoryInfo, FileIdBothDirectoryRestartInfo,
        GetFileInformationByHandleEx, FILE_FLAG_BACKUP_SEMANTICS, FILE_ID_BOTH_DIR_INFO,
        FILE_LIST_DIRECTORY, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };

    let mut out = HashMap::new();
    let w = crate::prim::wide_path(dir);
    // SAFETY: valid NUL-terminated path; the handle is closed below.
    let h = unsafe {
        CreateFileW(
            w.as_ptr(),
            FILE_LIST_DIRECTORY,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            std::ptr::null_mut(),
        )
    };
    if h == INVALID_HANDLE_VALUE {
        return out;
    }
    // u64 elements keep the buffer 8-byte aligned, as FILE_ID_BOTH_DIR_INFO needs.
    let mut buf = vec![0u64; 64 * 1024 / 8];
    let mut class = FileIdBothDirectoryRestartInfo;
    loop {
        // SAFETY: buffer pointer and byte length describe `buf`.
        let ok = unsafe {
            GetFileInformationByHandleEx(h, class, buf.as_mut_ptr().cast(), (buf.len() * 8) as u32)
        };
        if ok == 0 {
            break; // ERROR_NO_MORE_FILES or a real error: either way, done
        }
        class = FileIdBothDirectoryInfo;
        let base = buf.as_ptr().cast::<u8>();
        let mut off = 0usize;
        loop {
            // SAFETY: the OS filled a chain of records inside `buf`, each starting at `off`.
            let rec = unsafe { &*(base.add(off).cast::<FILE_ID_BOTH_DIR_INFO>()) };
            let name_len = rec.FileNameLength as usize / 2;
            // SAFETY: FileName holds FileNameLength bytes inside the same record.
            let name = unsafe { std::slice::from_raw_parts(rec.FileName.as_ptr(), name_len) };
            out.insert(
                OsString::from_wide(name),
                rec.FileId as u64 & ((1 << 48) - 1),
            );
            if rec.NextEntryOffset == 0 {
                break;
            }
            off += rec.NextEntryOffset as usize;
        }
    }
    // SAFETY: opened above.
    unsafe { CloseHandle(h) };
    out
}

#[cfg(not(windows))]
pub fn dir_keys(_dir: &Path) -> HashMap<OsString, u64> {
    HashMap::new() // Unix gets the inode from the metadata it already has
}

#[cfg(test)]
mod tests {
    #[cfg(windows)]
    #[test]
    fn lists_every_entry_with_distinct_ids() {
        let d = std::env::temp_dir().join(format!("cwz-diskorder-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("sub")).unwrap();
        for i in 0..300 {
            std::fs::write(d.join(format!("f{i}")), b"x").unwrap();
        }
        let keys = super::dir_keys(&d);
        std::fs::remove_dir_all(&d).unwrap();
        assert!(keys.contains_key(std::ffi::OsStr::new("sub")));
        assert!(keys.contains_key(std::ffi::OsStr::new("f299")));
        let mut ids: Vec<u64> = (0..300)
            .map(|i| keys[std::ffi::OsStr::new(&format!("f{i}"))])
            .collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), 300);
    }
}
