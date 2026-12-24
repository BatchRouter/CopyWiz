//! C ABI. Deliberately tiny and synchronous: plain structs in, plain structs out,
//! the full summary available as JSON, cancellation through a handle.
//! The matching header is `include/copywiz.h`.

use copywiz_core::{copy, Options};
use std::ffi::{c_char, CStr, CString};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

#[repr(C)]
pub struct CwzOptions {
    pub threads: u32,
    pub verify: u8,
    pub allow_clone: u8,
    pub preserve_times: u8,
    pub chunk_threshold_mib: u32,
    pub chunk_mib: u32,
}

#[repr(C)]
#[derive(Default)]
pub struct CwzSummary {
    pub files_copied: u64,
    pub files_failed: u64,
    pub bytes_copied: u64,
    pub verify_mismatches: u64,
    pub errors_total: u64,
    pub elapsed_secs: f64,
    /// Full summary as JSON; free with `cwz_string_free`. May be null.
    pub json: *mut c_char,
}

/// Opaque cancel handle.
pub struct CwzCancel(Arc<AtomicBool>);

pub const CWZ_OK: i32 = 0;
pub const CWZ_PARTIAL: i32 = 1;
pub const CWZ_ERR_ARGS: i32 = 2;
pub const CWZ_ERR_IO: i32 = 3;
pub const CWZ_ERR_PANIC: i32 = 4;

#[no_mangle]
pub extern "C" fn cwz_default_options() -> CwzOptions {
    let d = Options::default();
    CwzOptions {
        threads: 0,
        verify: 0,
        allow_clone: 1,
        preserve_times: 1,
        chunk_threshold_mib: (d.chunk_threshold >> 20) as u32,
        chunk_mib: (d.chunk_size >> 20) as u32,
    }
}

#[no_mangle]
pub extern "C" fn cwz_cancel_new() -> *mut CwzCancel {
    Box::into_raw(Box::new(CwzCancel(Arc::new(AtomicBool::new(false)))))
}

/// # Safety
/// `c` must come from `cwz_cancel_new` and not be freed yet.
#[no_mangle]
pub unsafe extern "C" fn cwz_cancel_trigger(c: *const CwzCancel) {
    if let Some(c) = c.as_ref() {
        c.0.store(true, Ordering::Relaxed);
    }
}

/// # Safety
/// `c` must come from `cwz_cancel_new`; it must not be used afterwards.
#[no_mangle]
pub unsafe extern "C" fn cwz_cancel_free(c: *mut CwzCancel) {
    if !c.is_null() {
        drop(Box::from_raw(c));
    }
}

/// Copy `src` to `dst` (UTF-8 paths). Returns CWZ_OK, CWZ_PARTIAL (some files failed or
/// did not verify, or the copy was cancelled) or an error code. `opts`, `cancel` and `out` may be null.
///
/// # Safety
/// `src`/`dst` must be valid NUL-terminated strings; non-null pointers must be valid.
#[no_mangle]
pub unsafe extern "C" fn cwz_copy(
    src: *const c_char,
    dst: *const c_char,
    opts: *const CwzOptions,
    cancel: *const CwzCancel,
    out: *mut CwzSummary,
) -> i32 {
    // Callers free `out.json` whatever the result, so it must never keep an uninitialized pointer.
    if !out.is_null() {
        out.write(CwzSummary::default());
    }
    let run = || -> i32 {
        let (Some(src), Some(dst)) = (cstr(src), cstr(dst)) else {
            return CWZ_ERR_ARGS;
        };
        let mut o = Options::default();
        if let Some(z) = opts.as_ref() {
            o.threads = z.threads as usize;
            o.verify = z.verify != 0;
            o.allow_clone = z.allow_clone != 0;
            o.preserve_times = z.preserve_times != 0;
            o.chunk_threshold = u64::from(z.chunk_threshold_mib.max(1)) << 20;
            o.chunk_size = u64::from(z.chunk_mib.max(1)) << 20;
        }
        o.cancel = cancel.as_ref().map(|c| c.0.clone());
        match copy(Path::new(src), Path::new(dst), &o) {
            Ok(s) => {
                if let Some(out) = out.as_mut() {
                    *out = CwzSummary {
                        files_copied: s.files_copied,
                        files_failed: s.files_failed,
                        bytes_copied: s.bytes_copied,
                        verify_mismatches: s.verify_mismatches,
                        errors_total: s.errors_total,
                        elapsed_secs: s.elapsed_secs,
                        json: CString::new(s.to_json())
                            .map_or(std::ptr::null_mut(), CString::into_raw),
                    };
                }
                if s.ok() {
                    CWZ_OK
                } else {
                    CWZ_PARTIAL
                }
            }
            Err(_) => CWZ_ERR_IO,
        }
    };
    catch_unwind(AssertUnwindSafe(run)).unwrap_or(CWZ_ERR_PANIC)
}

/// # Safety
/// `s` must be a string returned by this library, or null.
#[no_mangle]
pub unsafe extern "C" fn cwz_string_free(s: *mut c_char) {
    if !s.is_null() {
        drop(CString::from_raw(s));
    }
}

#[no_mangle]
pub extern "C" fn cwz_version() -> *const c_char {
    concat!(env!("CARGO_PKG_VERSION"), "\0").as_ptr().cast()
}

unsafe fn cstr<'a>(p: *const c_char) -> Option<&'a str> {
    if p.is_null() {
        return None;
    }
    CStr::from_ptr(p).to_str().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_copy_fills_in_the_summary() {
        let mut out = std::mem::MaybeUninit::<CwzSummary>::uninit();
        let null = std::ptr::null();
        // SAFETY: null paths are allowed and `out` points to writable memory.
        let code = unsafe { cwz_copy(null, null, null.cast(), null.cast(), out.as_mut_ptr()) };
        assert_eq!(code, CWZ_ERR_ARGS);
        // SAFETY: cwz_copy always fills in `out`.
        assert!(unsafe { out.assume_init() }.json.is_null());
    }
}
