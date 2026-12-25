//! A drive without hard links, such as FAT. This program answers for the system when the engine
//! asks for a hard link, so it is a test of its own.
#![cfg(all(target_os = "linux", target_env = "gnu"))]

use copywiz_core::{copy, Live, Options};
use std::ffi::{c_char, c_int, CString};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::atomic::{AtomicI32, Ordering::Relaxed};
use std::sync::Arc;

static REFUSAL: AtomicI32 = AtomicI32::new(0);

extern "C" {
    fn link(old: *const c_char, new: *const c_char) -> c_int;
    fn __errno_location() -> *mut c_int;
}

/// `fs::hard_link` calls this one, and not that of the system.
#[no_mangle]
extern "C" fn linkat(_: c_int, _: *const c_char, _: c_int, _: *const c_char, _: c_int) -> c_int {
    // SAFETY: the C library gives every thread a valid place for this number.
    unsafe { *__errno_location() = REFUSAL.load(Relaxed) };
    -1
}

#[test]
fn a_refused_hard_link_becomes_a_copy() {
    let root = std::env::temp_dir().join(format!("copywiz-no-links-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let (src, dst) = (root.join("src"), root.join("dst"));
    fs::create_dir_all(&src).unwrap();
    fs::write(src.join("a"), "data").unwrap();
    let c = |path: &Path| CString::new(path.to_str().unwrap()).unwrap();
    for name in ["b", "c"] {
        // SAFETY: both strings end with a zero and live until the call returns.
        assert_eq!(unsafe { link(c(&src.join("a")).as_ptr(), c(&src.join(name)).as_ptr()) }, 0);
    }
    let set_mode = |path: &Path, mode| fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    // EPERM, EMLINK, ENOSYS, EOPNOTSUPP
    for refusal in [1, 31, 38, 95] {
        REFUSAL.store(refusal, Relaxed);
        for verify in [false, true] {
            for existing in [false, true] {
                if existing {
                    fs::create_dir_all(&dst).unwrap();
                    for name in ["a", "b", "c"] {
                        fs::write(dst.join(name), "old").unwrap();
                    }
                    set_mode(&dst, 0o555);
                }
                let live = Arc::new(Live::default());
                let s = copy(&src, &dst, &Options { verify, live: Some(live.clone()), ..Options::default() }).unwrap();
                assert!(s.ok(), "{s:#?}");
                assert_eq!((s.files_total, s.bytes_copied, s.hardlinks_created), (3, 12, 0));
                assert_eq!(s.verified_files, if verify { 3 } else { 0 });
                assert_eq!(s.dropped["hardlinks_not_recreated"], 2);
                assert_eq!((live.files(), live.bytes()), ((3, 3), (12, 12)));
                for name in ["a", "b", "c"] {
                    assert_eq!(fs::read_to_string(dst.join(name)).unwrap(), "data");
                    let time = |folder: &Path| fs::metadata(folder.join(name)).unwrap().modified().unwrap();
                    assert_eq!(time(&src), time(&dst));
                }
                assert_eq!(fs::read_dir(&dst).unwrap().count(), 3);
                if existing {
                    assert_eq!(fs::metadata(&dst).unwrap().permissions().mode() & 0o777, 0o555);
                    set_mode(&dst, 0o755);
                }
                fs::remove_dir_all(&dst).unwrap();
            }
        }
    }
    // Another error is still one.
    REFUSAL.store(5, Relaxed);
    let s = copy(&src, &dst, &Options::default()).unwrap();
    assert!(!s.ok() && s.errors_total == 2, "{s:#?}");
    fs::remove_dir_all(&root).unwrap();
}
