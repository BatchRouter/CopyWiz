//! What kind of storage is behind a path: SSD, spinning disk, or a network share.
//!
//! The planner needs this because the best strategy flips with the medium: parallel chunked
//! writes keep an NVMe drive busy but make a hard disk's head jump back and forth.

use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Medium {
    /// Flash storage: no seek penalty, likes many requests in flight.
    Ssd,
    /// Spinning disk: every jump between locations costs milliseconds.
    Rotational,
    /// SMB / NFS / other network filesystem: latency per request, bandwidth capped by the link.
    Network,
    /// Could not tell (detection unsupported or failed).
    Unknown,
}

/// Best-effort detection; never fails, returns `Unknown` instead.
pub fn detect(path: &Path) -> Medium {
    imp::detect(path)
}

#[cfg(windows)]
mod imp {
    use super::Medium;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, GetDriveTypeW, GetVolumePathNameW, FILE_SHARE_READ, FILE_SHARE_WRITE,
        OPEN_EXISTING,
    };
    use windows_sys::Win32::System::Ioctl::{
        PropertyStandardQuery, StorageDeviceSeekPenaltyProperty, DEVICE_SEEK_PENALTY_DESCRIPTOR,
        DISK_EXTENT, IOCTL_STORAGE_QUERY_PROPERTY, STORAGE_PROPERTY_QUERY,
    };
    /// CTL_CODE(IOCTL_VOLUME_BASE 'V', 0, METHOD_BUFFERED, FILE_ANY_ACCESS); not exported by windows-sys.
    const IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS: u32 = 0x0056_0000;
    use windows_sys::Win32::System::IO::DeviceIoControl;

    const DRIVE_REMOTE: u32 = 4;

    fn wide(s: &std::ffi::OsStr) -> Vec<u16> {
        s.encode_wide().chain(std::iter::once(0)).collect()
    }

    pub fn detect(path: &Path) -> Medium {
        let Ok(abs) = std::path::absolute(path) else {
            return Medium::Unknown;
        };
        // Walk up to an existing ancestor: the destination may not exist yet.
        let existing = abs.ancestors().find(|p| p.exists()).unwrap_or(&abs);
        let mut root = [0u16; 512];
        let w = wide(existing.as_os_str());
        // SAFETY: valid NUL-terminated input, output buffer length passed correctly.
        if unsafe { GetVolumePathNameW(w.as_ptr(), root.as_mut_ptr(), root.len() as u32) } == 0 {
            return Medium::Unknown;
        }
        // SAFETY: `root` is NUL-terminated by the call above.
        if unsafe { GetDriveTypeW(root.as_ptr()) } == DRIVE_REMOTE {
            return Medium::Network;
        }
        let len = root.iter().position(|&c| c == 0).unwrap_or(0);
        let root = String::from_utf16_lossy(&root[..len]);
        let Some(letter) = root
            .strip_suffix('\\')
            .filter(|r| r.len() == 2 && r.ends_with(':'))
        else {
            return Medium::Unknown; // UNC paths and mounted folders: not resolved in v0.1
        };
        let volume = format!("\\\\.\\{letter}");
        if let Some(seeks) = seek_penalty(&volume) {
            return if seeks {
                Medium::Rotational
            } else {
                Medium::Ssd
            };
        }
        // Spanned / dynamic volumes don't answer directly: ask each physical disk under them.
        let disks = volume_disks(&volume);
        let answers: Vec<bool> = disks
            .iter()
            .filter_map(|n| seek_penalty(&format!("\\\\.\\PhysicalDrive{n}")))
            .collect();
        match answers.len() {
            0 => Medium::Unknown,
            n if n < disks.len() => Medium::Unknown,
            _ if answers.iter().any(|&s| s) => Medium::Rotational,
            _ => Medium::Ssd,
        }
    }

    /// Zero access rights: enough for these queries, and needs no admin.
    fn open_device(path: &str) -> Option<windows_sys::Win32::Foundation::HANDLE> {
        let device = wide(std::ffi::OsStr::new(path));
        // SAFETY: valid NUL-terminated device path; callers close the handle.
        let h = unsafe {
            CreateFileW(
                device.as_ptr(),
                0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                std::ptr::null(),
                OPEN_EXISTING,
                0,
                std::ptr::null_mut(),
            )
        };
        (h != INVALID_HANDLE_VALUE).then_some(h)
    }

    fn ioctl<I, O>(
        h: windows_sys::Win32::Foundation::HANDLE,
        code: u32,
        input: Option<&I>,
        out: &mut O,
    ) -> Option<u32> {
        let mut returned = 0u32;
        let (inp, inlen) = input.map_or((std::ptr::null(), 0), |i| {
            ((i as *const I).cast(), std::mem::size_of::<I>() as u32)
        });
        // SAFETY: buffers are valid for the sizes given; `O` is plain-old-data.
        let ok = unsafe {
            DeviceIoControl(
                h,
                code,
                inp,
                inlen,
                (out as *mut O).cast(),
                std::mem::size_of::<O>() as u32,
                &mut returned,
                std::ptr::null_mut(),
            )
        };
        (ok != 0).then_some(returned)
    }

    fn seek_penalty(device: &str) -> Option<bool> {
        let h = open_device(device)?;
        let query = STORAGE_PROPERTY_QUERY {
            PropertyId: StorageDeviceSeekPenaltyProperty,
            QueryType: PropertyStandardQuery,
            AdditionalParameters: [0],
        };
        // SAFETY: plain-old-data out struct, zeroed.
        let mut out: DEVICE_SEEK_PENALTY_DESCRIPTOR = unsafe { std::mem::zeroed() };
        let got = ioctl(h, IOCTL_STORAGE_QUERY_PROPERTY, Some(&query), &mut out);
        // SAFETY: h came from CreateFileW.
        unsafe { CloseHandle(h) };
        got.filter(|&n| n as usize >= std::mem::size_of::<DEVICE_SEEK_PENALTY_DESCRIPTOR>())
            .map(|_| out.IncursSeekPenalty)
    }

    fn volume_disks(volume: &str) -> Vec<u32> {
        #[repr(C)]
        struct Extents {
            count: u32,
            extents: [DISK_EXTENT; 16],
        }
        let Some(h) = open_device(volume) else {
            return Vec::new();
        };
        // SAFETY: plain-old-data out struct, zeroed.
        let mut out: Extents = unsafe { std::mem::zeroed() };
        let got = ioctl::<(), _>(h, IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS, None, &mut out);
        // SAFETY: h came from CreateFileW.
        unsafe { CloseHandle(h) };
        if got.is_none() {
            return Vec::new();
        }
        let mut disks: Vec<u32> = out.extents[..(out.count as usize).min(16)]
            .iter()
            .map(|e| e.DiskNumber)
            .collect();
        disks.sort_unstable();
        disks.dedup();
        disks
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use super::Medium;
    use std::os::unix::fs::MetadataExt;
    use std::path::Path;

    pub fn detect(path: &Path) -> Medium {
        let Ok(abs) = std::fs::canonicalize(path.ancestors().find(|p| p.exists()).unwrap_or(path))
        else {
            return Medium::Unknown;
        };
        if is_network_fs(&abs) {
            return Medium::Network;
        }
        let Ok(meta) = std::fs::metadata(&abs) else {
            return Medium::Unknown;
        };
        let dev = meta.dev();
        let (major, minor) = (
            ((dev >> 32) & 0xffff_f000) | ((dev >> 8) & 0xfff),
            ((dev >> 12) & 0xffff_ff00) | (dev & 0xff),
        );
        // A partition's queue settings live on its parent disk.
        for p in [
            format!("/sys/dev/block/{major}:{minor}/queue/rotational"),
            format!("/sys/dev/block/{major}:{minor}/../queue/rotational"),
        ] {
            if let Ok(s) = std::fs::read_to_string(&p) {
                return if s.trim() == "1" {
                    Medium::Rotational
                } else {
                    Medium::Ssd
                };
            }
        }
        Medium::Unknown
    }

    fn is_network_fs(abs: &Path) -> bool {
        let Ok(mounts) = std::fs::read_to_string("/proc/self/mounts") else {
            return false;
        };
        mounts
            .lines()
            .filter_map(|l| {
                let mut f = l.split_whitespace();
                let _src = f.next()?;
                Some((f.next()?, f.next()?))
            })
            .filter(|(mnt, _)| abs.starts_with(mnt))
            .max_by_key(|(mnt, _)| mnt.len())
            .is_some_and(|(_, fs)| {
                matches!(
                    fs,
                    "nfs" | "nfs4" | "cifs" | "smb3" | "fuse.sshfs" | "9p" | "ceph" | "glusterfs"
                )
            })
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
mod imp {
    use super::Medium;
    use std::path::Path;
    // macOS and others: Apple hardware is flash; network shares not yet detected in v0.1.
    pub fn detect(_path: &Path) -> Medium {
        Medium::Unknown
    }
}
