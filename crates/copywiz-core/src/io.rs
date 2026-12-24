//! Copy primitives for each rung of the ladder, plus hashing for verification.

use crate::live::Meter;
#[cfg(target_os = "linux")]
use crate::live::STEP;
use rayon::prelude::*;
use std::cell::RefCell;
use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, Read, Write};
use std::path::Path;

/// Size of one read/write call. Big enough to keep NVMe busy, small enough to stay in cache.
const IO_SIZE: usize = 4 << 20;

thread_local! {
    static BUF: RefCell<Vec<u8>> = RefCell::new(vec![0u8; IO_SIZE]);
}

/// The result of hashing during a copy: one hash for small files, one per chunk for big ones.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Digest {
    Whole(blake3::Hash),
    Chunks(Vec<blake3::Hash>),
}

/// Make sure the destination can be overwritten (clears a read-only flag left by an earlier run).
pub fn prepare_dst(dst: &Path) -> io::Result<()> {
    match fs::symlink_metadata(dst) {
        Ok(m) if m.is_file() => {
            let mut p = m.permissions();
            if p.readonly() {
                // Not `set_readonly(false)` on Unix: that would let every user write.
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    p.set_mode(p.mode() | 0o200);
                }
                #[cfg(not(unix))]
                #[allow(clippy::permissions_set_readonly_false)]
                p.set_readonly(false);
                fs::set_permissions(dst, p)?;
            }
            Ok(())
        }
        Ok(_) | Err(_) => Ok(()),
    }
}

/// Rung 1: ask the filesystem to share blocks. Fails fast where unsupported (e.g. NTFS).
pub fn clone_file(src: &Path, dst: &Path) -> io::Result<()> {
    if dst.exists() {
        // Keep the old copy if the source can't be read.
        File::open(src)?;
        fs::remove_file(dst)?;
    }
    reflink_copy::reflink(src, dst)
}

/// How [`os_copy`] copies on Windows.
#[cfg_attr(not(windows), allow(dead_code))]
pub struct WinCopy {
    /// Bypass the file cache, as robocopy /J does, for huge files.
    pub unbuffered: bool,
    /// (creation, last access) as FILETIME values to stamp on the destination *during* the copy,
    /// through the handle CopyFileExW hands its progress callback. CopyFileExW itself keeps only
    /// the modification time, so this saves reopening every file afterwards.
    pub times: Option<(u64, u64)>,
    /// Hash source and destination through CopyFileExW's own open handles when the data stream is
    /// done, so verification needs no extra file opens.
    pub verify: bool,
    /// Use CopyFile2 (what robocopy uses) instead of CopyFileExW.
    pub copyfile2: bool,
    pub extra_flags: u32,
}

/// Rung 2: the OS copy primitive (CopyFileExW / copy_file_range / fclonefileat+fcopyfile).
pub fn os_copy(src: &Path, dst: &Path, how: &WinCopy, meter: &Meter) -> io::Result<OsCopyOut> {
    #[cfg(windows)]
    {
        if how.copyfile2 {
            win_copy2(src, dst, how)
        } else {
            win_copy(src, dst, how, meter)
        }
    }
    #[cfg(not(windows))]
    {
        let _ = how;
        #[cfg(target_os = "linux")]
        if meter.follows(fs::metadata(src)?.len()) {
            return stepped_copy(src, dst, meter).map(|()| OsCopyOut::default());
        }
        #[cfg(not(target_os = "linux"))]
        let _ = meter;
        fs::copy(src, dst).map(|_| OsCopyOut::default())
    }
}

/// What `fs::copy` does (the kernel moves the data, the access rights come along), in steps that
/// can be counted and stopped.
#[cfg(target_os = "linux")]
fn stepped_copy(src: &Path, dst: &Path, meter: &Meter) -> io::Result<()> {
    let input = File::open(src)?;
    let meta = input.metadata()?;
    let output = create_dst(dst, &meta, false)?;
    if !kernel_copy_range(&input, &output, 0, meta.len(), meter)? {
        range_copy(&input, &output, 0, meta.len(), None, meter)?;
    }
    output.set_permissions(meta.permissions())
}

#[derive(Debug, Default)]
pub struct OsCopyOut {
    /// Creation/access times were stamped during the copy.
    pub times_done: bool,
    /// (source, destination) BLAKE3, hashed through the copy's own handles.
    pub hashes: Option<(blake3::Hash, blake3::Hash)>,
}

/// Hash `len` bytes through an existing handle with positional reads (doesn't move its file pointer).
#[cfg(windows)]
fn hash_handle(h: windows_sys::Win32::Foundation::HANDLE, len: u64) -> io::Result<blake3::Hash> {
    use std::os::windows::io::FromRawHandle;
    // SAFETY: borrowed for the duration of this call only; ManuallyDrop never closes it.
    let f = std::mem::ManuallyDrop::new(unsafe { File::from_raw_handle(h as _) });
    let mut hasher = blake3::Hasher::new();
    BUF.with(|b| -> io::Result<()> {
        let mut buf = b.borrow_mut();
        let mut off = 0u64;
        while off < len {
            let want = ((len - off) as usize).min(buf.len());
            let n = read_full_at(&f, &mut buf[..want], off)?;
            if n == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "short read while hashing",
                ));
            }
            hasher.update(&buf[..n]);
            off += n as u64;
        }
        Ok(())
    })?;
    Ok(hasher.finalize())
}

/// Wide, NUL-terminated, long-path-safe (`\\?\` / `\\?\UNC\`) form of a path.
#[cfg(windows)]
pub(crate) fn wide_path(p: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    let abs = std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf());
    let w: Vec<u16> = abs.as_os_str().encode_wide().collect();
    let bs = b'\\' as u16;
    let mut v: Vec<u16> =
        if w.starts_with(&[bs, bs, b'?' as u16, bs]) || w.starts_with(&[bs, bs, b'.' as u16, bs]) {
            w
        } else if w.starts_with(&[bs, bs]) {
            r"\\?\UNC\"
                .encode_utf16()
                .chain(w[2..].iter().copied())
                .collect()
        } else {
            r"\\?\".encode_utf16().chain(w).collect()
        };
    v.push(0);
    v
}

#[cfg(windows)]
fn win_copy(src: &Path, dst: &Path, how: &WinCopy, meter: &Meter) -> io::Result<OsCopyOut> {
    use std::ffi::c_void;
    use windows_sys::Win32::Foundation::{FILETIME, HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        CopyFileExW, SetFileTime, CALLBACK_CHUNK_FINISHED, COPY_FILE_NO_BUFFERING,
        LPPROGRESS_ROUTINE_CALLBACK_REASON, PROGRESS_CANCEL, PROGRESS_CONTINUE,
    };

    struct Ctx<'a> {
        meter: &'a Meter<'a>,
        seen: u64,
        created: FILETIME,
        accessed: FILETIME,
        want: bool,
        done: bool,
        verify: bool,
        hashes: Option<(blake3::Hash, blake3::Hash)>,
    }
    fn ft(v: u64) -> FILETIME {
        FILETIME {
            dwLowDateTime: v as u32,
            dwHighDateTime: (v >> 32) as u32,
        }
    }
    unsafe extern "system" fn progress(
        _total: i64,
        transferred: i64,
        stream_size: i64,
        stream_transferred: i64,
        stream_number: u32,
        reason: LPPROGRESS_ROUTINE_CALLBACK_REASON,
        src: HANDLE,
        dst: HANDLE,
        data: *const c_void,
    ) -> u32 {
        // SAFETY: `data` is the &mut Ctx passed to CopyFileExW below, alive for the whole call.
        let ctx = unsafe { &mut *(data as *mut Ctx) };
        let transferred = transferred as u64;
        let more = transferred.saturating_sub(ctx.seen);
        ctx.seen = transferred;
        if ctx.meter.step(more).is_err() {
            // CopyFileExW removes the unfinished file.
            return PROGRESS_CANCEL;
        }
        if ctx.want && !ctx.done && !dst.is_null() && dst != INVALID_HANDLE_VALUE {
            // SAFETY: CopyFileExW's own open destination handle; null = leave last-write time alone.
            ctx.done =
                unsafe { SetFileTime(dst, &ctx.created, &ctx.accessed, std::ptr::null()) } != 0;
        }
        // Main data stream finished: hash both sides through these handles. If the destination
        // handle can't be read, `hashes` stays None and the caller verifies by reopening.
        if ctx.verify
            && ctx.hashes.is_none()
            && reason == CALLBACK_CHUNK_FINISHED
            && stream_number == 1
            && stream_transferred == stream_size
            && !src.is_null()
            && !dst.is_null()
        {
            let len = stream_size as u64;
            if let (Ok(a), Ok(b)) = (hash_handle(src, len), hash_handle(dst, len)) {
                ctx.hashes = Some((a, b));
            }
        }
        PROGRESS_CONTINUE
    }

    let &WinCopy {
        unbuffered,
        times,
        extra_flags,
        ..
    } = how;
    let (c, a) = times.unwrap_or((0, 0));
    let verify = how.verify && !unbuffered; // unbuffered handles need aligned reads: verify by reopening
    let follow = meter.follows(fs::metadata(src)?.len());
    let mut ctx = Ctx {
        meter,
        seen: 0,
        created: ft(c),
        accessed: ft(a),
        want: times.is_some(),
        done: false,
        verify,
        hashes: None,
    };
    let (s, d) = (wide_path(src), wide_path(dst));
    let flags = extra_flags
        | if unbuffered {
            COPY_FILE_NO_BUFFERING
        } else {
            0
        };
    // SAFETY: NUL-terminated paths; callback + context valid for the duration of the call.
    let ok = unsafe {
        CopyFileExW(
            s.as_ptr(),
            d.as_ptr(),
            (times.is_some() || verify || follow).then_some(progress as _),
            (&mut ctx as *mut Ctx).cast(),
            std::ptr::null_mut(),
            flags,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(OsCopyOut {
        times_done: ctx.done,
        hashes: ctx.hashes,
    })
}

/// CopyFile2 variant of [`win_copy`]: same tricks (times + hashes through its own handles),
/// done in the STREAM_FINISHED message.
#[cfg(windows)]
fn win_copy2(src: &Path, dst: &Path, how: &WinCopy) -> io::Result<OsCopyOut> {
    use std::ffi::c_void;
    use windows_sys::Win32::Foundation::{FILETIME, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        CopyFile2, SetFileTime, COPYFILE2_CALLBACK_STREAM_FINISHED, COPYFILE2_EXTENDED_PARAMETERS,
        COPYFILE2_MESSAGE, COPYFILE2_MESSAGE_ACTION, COPYFILE2_PROGRESS_CONTINUE,
        COPY_FILE_NO_BUFFERING,
    };

    struct Ctx {
        created: FILETIME,
        accessed: FILETIME,
        want: bool,
        done: bool,
        verify: bool,
        hashes: Option<(blake3::Hash, blake3::Hash)>,
    }
    fn ft(v: u64) -> FILETIME {
        FILETIME {
            dwLowDateTime: v as u32,
            dwHighDateTime: (v >> 32) as u32,
        }
    }
    unsafe extern "system" fn progress(
        msg: *const COPYFILE2_MESSAGE,
        data: *const c_void,
    ) -> COPYFILE2_MESSAGE_ACTION {
        // SAFETY: `data` is our &mut Ctx (alive for the CopyFile2 call); `msg` is valid for this call.
        let (ctx, msg) = unsafe { (&mut *(data as *mut Ctx), &*msg) };
        if msg.Type == COPYFILE2_CALLBACK_STREAM_FINISHED {
            // SAFETY: the union member matching `Type`.
            let info = unsafe { msg.Info.StreamFinished };
            let (sf, df) = (info.hSourceFile, info.hDestinationFile);
            if info.dwStreamNumber == 1 && !df.is_null() && df != INVALID_HANDLE_VALUE {
                if ctx.want && !ctx.done {
                    // SAFETY: CopyFile2's own open destination handle.
                    ctx.done =
                        unsafe { SetFileTime(df, &ctx.created, &ctx.accessed, std::ptr::null()) }
                            != 0;
                }
                if ctx.verify && ctx.hashes.is_none() && !sf.is_null() {
                    let len = info.uliStreamSize;
                    if let (Ok(a), Ok(b)) = (hash_handle(sf, len), hash_handle(df, len)) {
                        ctx.hashes = Some((a, b));
                    }
                }
            }
        }
        COPYFILE2_PROGRESS_CONTINUE
    }

    let &WinCopy {
        unbuffered,
        times,
        extra_flags,
        ..
    } = how;
    let (c, a) = times.unwrap_or((0, 0));
    let verify = how.verify && !unbuffered;
    let mut ctx = Ctx {
        created: ft(c),
        accessed: ft(a),
        want: times.is_some(),
        done: false,
        verify,
        hashes: None,
    };
    let params = COPYFILE2_EXTENDED_PARAMETERS {
        dwSize: std::mem::size_of::<COPYFILE2_EXTENDED_PARAMETERS>() as u32,
        dwCopyFlags: extra_flags
            | if unbuffered {
                COPY_FILE_NO_BUFFERING
            } else {
                0
            },
        pfCancel: std::ptr::null_mut(),
        pProgressRoutine: (times.is_some() || verify).then_some(progress as _),
        pvCallbackContext: (&mut ctx as *mut Ctx).cast(),
    };
    let (s, d) = (wide_path(src), wide_path(dst));
    // SAFETY: NUL-terminated paths; params/callback/context valid for the duration of the call.
    let hr = unsafe { CopyFile2(s.as_ptr(), d.as_ptr(), &params) };
    if hr < 0 {
        // HRESULT_FROM_WIN32 -> the Win32 code; otherwise keep the raw HRESULT.
        let code = if (hr as u32 >> 16) & 0x1fff == 7 {
            hr & 0xffff
        } else {
            hr
        };
        return Err(io::Error::from_raw_os_error(code));
    }
    Ok(OsCopyOut {
        times_done: ctx.done,
        hashes: ctx.hashes,
    })
}

/// Create an empty file at `dst`, private like the source. Fails when something has the name.
pub fn claim(dst: &Path, src: &Metadata) -> io::Result<()> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
        options.mode(src.mode() & 0o777 | 0o200);
    }
    #[cfg(not(unix))]
    let _ = src;
    options.open(dst).map(drop)
}

/// Create or empty the destination. On Unix it gets the source's access rights before any data,
/// so nobody else can read a private file while it is being copied.
fn create_dst(dst: &Path, src: &Metadata, read: bool) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(read).write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
        // Writable for us even when the source isn't: `chunked_copy` opens it again.
        let mode = src.mode() & 0o777 | 0o200;
        let file = options.mode(mode).open(dst)?;
        // An existing file keeps its old rights. If they can't be changed, `meta` reports it later.
        if file.metadata()?.mode() & 0o777 & !mode != 0 {
            let _ = file.set_permissions(fs::Permissions::from_mode(mode));
        }
        Ok(file)
    }
    #[cfg(not(unix))]
    {
        let _ = src;
        options.open(dst)
    }
}

/// Rung 3: single-threaded read/write loop, optionally hashing as the bytes pass by.
/// Returns the still-open destination so metadata can be set without reopening the file.
///
/// The destination is pre-sized to `size_hint` first. On NTFS this is decisive: CopyFileExW
/// with COPY_FILE_DISABLE_PRE_ALLOCATION copied 18,573 small files in 17-19 s instead of 3.1-3.5 s
/// (bench FINDINGS), and this loop without pre-sizing behaved the same way.
///
/// With `hash`, the destination is opened read+write and hashed back through the same handle
/// right after writing: reopening a just-written file is very slow on Windows with Defender
/// (bench FINDINGS: 23 s vs 3.2 s for 18,573 files), so the second digest comes back here.
pub fn buffered_copy(
    src: &Path,
    dst: &Path,
    meta: &Metadata,
    size_hint: u64,
    hash: bool,
    src_flags: u32,
    meter: &Meter,
) -> io::Result<(Option<(Digest, blake3::Hash)>, File)> {
    let mut input = open_src(src, src_flags)?;
    let mut output = create_dst(dst, meta, hash)?;
    if size_hint > 0 {
        output.set_len(size_hint)?;
    }
    let mut hasher = hash.then(blake3::Hasher::new);
    let written = BUF.with(|b| -> io::Result<u64> {
        let mut buf = b.borrow_mut();
        let mut total = 0u64;
        loop {
            let n = match input.read(&mut buf[..]) {
                Ok(0) => return Ok(total),
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            };
            if let Some(h) = hasher.as_mut() {
                h.update(&buf[..n]);
            }
            output.write_all(&buf[..n])?;
            total += n as u64;
            meter.step(n as u64)?;
        }
    })?;
    if written != size_hint {
        // The source changed size since the scan: end the copy exactly where the data ended.
        output.set_len(written)?;
    }
    let pair = match hasher {
        Some(h) => Some((
            Digest::Whole(h.finalize()),
            hash_file_range(&output, written)?,
        )),
        None => None,
    };
    Ok((pair, output))
}

/// Open a source for reading; on Windows `flags` are extra CreateFile flags
/// (e.g. FILE_FLAG_SEQUENTIAL_SCAN 0x08000000) for experiments.
fn open_src(src: &Path, flags: u32) -> io::Result<File> {
    #[cfg(windows)]
    if flags != 0 {
        use std::os::windows::fs::OpenOptionsExt;
        return OpenOptions::new().read(true).custom_flags(flags).open(src);
    }
    let _ = flags;
    File::open(src)
}

/// BLAKE3 of the first `len` bytes of an open file, via positional reads.
fn hash_file_range(f: &File, len: u64) -> io::Result<blake3::Hash> {
    let mut hasher = blake3::Hasher::new();
    BUF.with(|b| -> io::Result<()> {
        let mut buf = b.borrow_mut();
        let mut off = 0u64;
        while off < len {
            let want = ((len - off) as usize).min(buf.len());
            let n = read_full_at(f, &mut buf[..want], off)?;
            if n == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "short read while hashing",
                ));
            }
            hasher.update(&buf[..n]);
            off += n as u64;
        }
        Ok(())
    })?;
    Ok(hasher.finalize())
}

/// Rung 4: split the file into chunks and copy them in parallel with positional reads/writes.
///
/// Every chunk opens its own handles: on Windows, synchronous I/O on one shared handle is
/// serialized by the kernel, which would quietly turn this back into a single-threaded copy.
pub fn chunked_copy(
    src: &Path,
    dst: &Path,
    meta: &Metadata,
    size: u64,
    chunk: u64,
    hash: bool,
    meter: &Meter,
) -> io::Result<(Option<Digest>, File)> {
    // Keep the old copy if the source can't be read.
    File::open(src)?;
    // Create and pre-size the destination so chunks can land anywhere, in any order.
    // This handle stays open so metadata can be applied at the end without a reopen.
    let out = create_dst(dst, meta, false)?;
    out.set_len(size)?;
    let ranges = chunk_ranges(size, chunk);
    let hashes: Vec<Option<blake3::Hash>> = ranges
        .par_iter()
        .map(|&(off, len)| copy_range(src, dst, off, len, hash, meter))
        .collect::<io::Result<_>>()?;
    // Only the size seen by the scan was copied: a file that grew would be cut off.
    if fs::metadata(src)?.len() != size {
        return Err(io::Error::other("the source changed size during the copy"));
    }
    Ok((
        hash.then(|| Digest::Chunks(hashes.into_iter().flatten().collect())),
        out,
    ))
}

fn copy_range(
    src: &Path,
    dst: &Path,
    off: u64,
    len: u64,
    hash: bool,
    meter: &Meter,
) -> io::Result<Option<blake3::Hash>> {
    let input = File::open(src)?;
    let output = OpenOptions::new().write(true).open(dst)?;
    // Linux: when we don't need to see the bytes, let the kernel move them
    // (no user-space copy; reflink on btrfs/XFS; server-side copy on NFS 4.2).
    #[cfg(target_os = "linux")]
    if !hash && kernel_copy_range(&input, &output, off, len, meter)? {
        return Ok(None);
    }
    let mut hasher = hash.then(blake3::Hasher::new);
    range_copy(&input, &output, off, len, hasher.as_mut(), meter)?;
    Ok(hasher.map(|h| h.finalize()))
}

/// Read and write one range, optionally hashing as the bytes pass by.
fn range_copy(
    input: &File,
    output: &File,
    off: u64,
    len: u64,
    mut hasher: Option<&mut blake3::Hasher>,
    meter: &Meter,
) -> io::Result<()> {
    BUF.with(|b| -> io::Result<()> {
        let mut buf = b.borrow_mut();
        let mut done = 0u64;
        while done < len {
            let want = ((len - done) as usize).min(buf.len());
            let n = read_full_at(input, &mut buf[..want], off + done)?;
            if n == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "source shrank during copy",
                ));
            }
            if let Some(h) = hasher.as_mut() {
                h.update(&buf[..n]);
            }
            write_all_at(output, &buf[..n], off + done)?;
            done += n as u64;
            meter.step(n as u64)?;
        }
        Ok(())
    })
}

/// copy_file_range over one range. `Ok(false)` = the kernel can't do it for this pair of files
/// (cross-filesystem since 5.19, old kernel, special filesystem); the caller falls back.
#[cfg(target_os = "linux")]
fn kernel_copy_range(
    input: &File,
    output: &File,
    off: u64,
    len: u64,
    meter: &Meter,
) -> io::Result<bool> {
    use rustix::io::Errno;
    let (mut off_in, mut off_out, mut left) = (off, off, len);
    let most = if meter.follows(u64::MAX) {
        STEP
    } else {
        1 << 30
    };
    while left > 0 {
        let want = left.min(most) as usize;
        match rustix::fs::copy_file_range(
            input,
            Some(&mut off_in),
            output,
            Some(&mut off_out),
            want,
        ) {
            Ok(0) => {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "source shrank during copy",
                ))
            }
            Ok(n) => {
                left -= n as u64;
                meter.step(n as u64)?;
            }
            Err(Errno::INTR) => {}
            Err(Errno::XDEV | Errno::NOSYS | Errno::OPNOTSUPP | Errno::INVAL) if left == len => {
                return Ok(false)
            }
            Err(e) => return Err(e.into()),
        }
    }
    Ok(true)
}

/// Hash a file the same way the copy did, so the two digests are comparable.
pub fn hash_like(path: &Path, size: u64, chunk: u64, shape: &Digest) -> io::Result<Digest> {
    match shape {
        Digest::Whole(_) => {
            let mut f = File::open(path)?;
            let mut h = blake3::Hasher::new();
            BUF.with(|b| -> io::Result<()> {
                let mut buf = b.borrow_mut();
                loop {
                    let n = f.read(&mut buf[..])?;
                    if n == 0 {
                        return Ok(());
                    }
                    h.update(&buf[..n]);
                }
            })?;
            Ok(Digest::Whole(h.finalize()))
        }
        Digest::Chunks(_) => {
            let hashes = chunk_ranges(size, chunk)
                .par_iter()
                .map(|&(off, len)| hash_range(path, off, len))
                .collect::<io::Result<Vec<_>>>()?;
            Ok(Digest::Chunks(hashes))
        }
    }
}

fn hash_range(path: &Path, off: u64, len: u64) -> io::Result<blake3::Hash> {
    let f = File::open(path)?;
    let mut h = blake3::Hasher::new();
    BUF.with(|b| -> io::Result<()> {
        let mut buf = b.borrow_mut();
        let mut done = 0u64;
        while done < len {
            let want = ((len - done) as usize).min(buf.len());
            let n = read_full_at(&f, &mut buf[..want], off + done)?;
            if n == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "file shorter than expected",
                ));
            }
            h.update(&buf[..n]);
            done += n as u64;
        }
        Ok(())
    })?;
    Ok(h.finalize())
}

fn chunk_ranges(size: u64, chunk: u64) -> Vec<(u64, u64)> {
    let chunk = chunk.max(1);
    let mut v = Vec::with_capacity((size / chunk + 1) as usize);
    let mut off = 0;
    while off < size {
        let len = chunk.min(size - off);
        v.push((off, len));
        off += len;
    }
    v
}

fn read_full_at(f: &File, buf: &mut [u8], off: u64) -> io::Result<usize> {
    let mut filled = 0;
    while filled < buf.len() {
        match pread(f, &mut buf[filled..], off + filled as u64) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(filled)
}

fn write_all_at(f: &File, mut buf: &[u8], mut off: u64) -> io::Result<()> {
    while !buf.is_empty() {
        match pwrite(f, buf, off) {
            Ok(0) => return Err(io::Error::new(io::ErrorKind::WriteZero, "write returned 0")),
            Ok(n) => {
                buf = &buf[n..];
                off += n as u64;
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

#[cfg(unix)]
fn pread(f: &File, buf: &mut [u8], off: u64) -> io::Result<usize> {
    std::os::unix::fs::FileExt::read_at(f, buf, off)
}
#[cfg(unix)]
fn pwrite(f: &File, buf: &[u8], off: u64) -> io::Result<usize> {
    std::os::unix::fs::FileExt::write_at(f, buf, off)
}
#[cfg(windows)]
fn pread(f: &File, buf: &mut [u8], off: u64) -> io::Result<usize> {
    std::os::windows::fs::FileExt::seek_read(f, buf, off)
}
#[cfg(windows)]
fn pwrite(f: &File, buf: &[u8], off: u64) -> io::Result<usize> {
    std::os::windows::fs::FileExt::seek_write(f, buf, off)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_cover_file_exactly() {
        let r = chunk_ranges(10, 4);
        assert_eq!(r, vec![(0, 4), (4, 4), (8, 2)]);
        assert!(chunk_ranges(0, 4).is_empty());
    }

    #[test]
    fn a_source_that_grew_since_the_scan_is_not_cut_off() {
        let src = std::env::temp_dir().join(format!("cwz-grown-{}", std::process::id()));
        let dst = src.with_extension("copy");
        fs::write(&src, b"longer than before").unwrap();
        let meta = fs::metadata(&src).unwrap();
        assert!(chunked_copy(&src, &dst, &meta, 6, 4, false, &Meter::new(None, None)).is_err());
        fs::remove_file(&src).unwrap();
        fs::remove_file(&dst).unwrap();
    }

    #[test]
    fn a_missing_source_leaves_the_old_copy() {
        let old = std::env::temp_dir().join(format!("cwz-keep-{}", std::process::id()));
        fs::write(&old, b"old").unwrap();
        assert!(clone_file(&old.with_extension("missing"), &old).is_err());
        assert_eq!(fs::read(&old).unwrap(), b"old");
        fs::remove_file(&old).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn private_files_are_private_from_the_start() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("cwz-modes-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let (src, new, old) = (dir.join("src"), dir.join("new"), dir.join("old"));
        for (path, mode) in [(&src, 0o400), (&old, 0o644)] {
            fs::write(path, b"x").unwrap();
            fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
        }
        let meta = fs::metadata(&src).unwrap();
        for dst in [&new, &old] {
            let file = create_dst(dst, &meta, false).unwrap();
            assert_eq!(file.metadata().unwrap().permissions().mode() & 0o777, 0o600);
        }
        fs::set_permissions(&old, fs::Permissions::from_mode(0o444)).unwrap();
        prepare_dst(&old).unwrap();
        assert_eq!(
            fs::metadata(&old).unwrap().permissions().mode() & 0o777,
            0o644
        );
        fs::remove_dir_all(&dir).unwrap();
    }
}
