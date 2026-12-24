//! End-to-end: copy a tree with every strategy and check bytes + timestamps survive.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use copywiz_core::{copy, Options};

fn tmp(name: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!("copywiz-test-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&p);
    p
}

fn make_tree(root: &Path) {
    fs::create_dir_all(root.join("a/b/c")).unwrap();
    fs::create_dir_all(root.join("empty")).unwrap();
    let mut seed = 0x9E37_79B9_7F4A_7C15u64;
    let mut bytes = |n: usize| {
        (0..n)
            .map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                seed as u8
            })
            .collect::<Vec<u8>>()
    };
    fs::write(root.join("zero.bin"), b"").unwrap();
    fs::write(root.join("a/small.txt"), bytes(3000)).unwrap();
    fs::write(root.join("a/b/medium.bin"), bytes(700_000)).unwrap();
    // Bigger than the test chunk threshold (1 MiB) and not a multiple of the chunk size.
    fs::write(root.join("a/b/c/big.bin"), bytes(5 * 1024 * 1024 + 12_345)).unwrap();
    let old = SystemTime::UNIX_EPOCH + Duration::from_secs(1_500_000_000);
    for f in ["a/small.txt", "a/b/c/big.bin"] {
        let file = fs::File::options().write(true).open(root.join(f)).unwrap();
        #[allow(unused_mut)]
        let mut t = fs::FileTimes::new().set_modified(old);
        #[cfg(windows)]
        {
            use std::os::windows::fs::FileTimesExt;
            t = t.set_created(old - Duration::from_secs(86_400));
        }
        file.set_times(t).unwrap();
    }
    let ro = root.join("a/b/medium.bin");
    let mut p = fs::metadata(&ro).unwrap().permissions();
    p.set_readonly(true);
    fs::set_permissions(&ro, p).unwrap();
}

fn cleanup(p: &Path) {
    for e in walkdir::WalkDir::new(p).into_iter().flatten() {
        let mut perm = match fs::metadata(e.path()) { Ok(m) => m.permissions(), Err(_) => continue };
        #[allow(clippy::permissions_set_readonly_false)]
        perm.set_readonly(false);
        let _ = fs::set_permissions(e.path(), perm);
    }
    let _ = fs::remove_dir_all(p);
}

fn assert_same(src: &Path, dst: &Path) {
    for e in walkdir::WalkDir::new(src).min_depth(1) {
        let e = e.unwrap();
        let rel = e.path().strip_prefix(src).unwrap();
        let other = dst.join(rel);
        let (a, b) = (fs::metadata(e.path()).unwrap(), fs::metadata(&other).unwrap());
        assert_eq!(a.is_dir(), b.is_dir(), "{rel:?}");
        if a.is_file() {
            assert_eq!(fs::read(e.path()).unwrap(), fs::read(&other).unwrap(), "content {rel:?}");
            assert_eq!(a.modified().unwrap(), b.modified().unwrap(), "mtime {rel:?}");
            assert_eq!(a.permissions().readonly(), b.permissions().readonly(), "read-only {rel:?}");
            if cfg!(windows) {
                assert_eq!(a.created().unwrap(), b.created().unwrap(), "creation time {rel:?}");
            }
        }
    }
}

fn run(name: &str, opts: Options) {
    let (src, dst) = (tmp(&format!("{name}-src")), tmp(&format!("{name}-dst")));
    make_tree(&src);
    let s = copy(&src, &dst, &opts).unwrap();
    assert!(s.ok(), "{s:#?}");
    assert_eq!(s.files_copied, 4);
    assert_same(&src, &dst);
    // Second run over an existing destination must also work.
    let s2 = copy(&src, &dst, &opts).unwrap();
    assert!(s2.ok(), "{s2:#?}");
    cleanup(&src);
    cleanup(&dst);
}

fn small_chunks() -> Options {
    Options { chunk_threshold: 1 << 20, chunk_size: 1 << 20, ..Options::default() }
}

#[test]
fn default_strategies() {
    run("default", small_chunks());
}

#[test]
fn verified_inline_hashing() {
    let s = Options { verify: true, ..small_chunks() };
    run("verify", s);
}

#[test]
fn verified_without_inline_hashing() {
    // Huge threshold + no clone => os_copy path, verification must hash both sides.
    run("verify-os", Options { verify: true, allow_clone: false, chunk_threshold: u64::MAX, ..Options::default() });
}

#[test]
fn deferred_close_buffered() {
    run("deferred", Options { force_strategy: Some(copywiz_core::plan::Strategy::Buffered), deferred_close: 4, ..small_chunks() });
}

#[test]
fn pipelined_scan() {
    run("pipeline", Options { pipeline: true, ..small_chunks() });
}

#[test]
fn pipelined_verify() {
    run("pipeline-verify", Options { pipeline: true, verify: true, ..small_chunks() });
}

#[test]
fn copyfile2_api() {
    run("cf2", Options { copyfile2: true, ..small_chunks() });
    run("cf2-verify", Options { copyfile2: true, verify: true, allow_clone: false, chunk_threshold: u64::MAX, ..Options::default() });
}

#[test]
fn disk_order() {
    run("disk-order", Options { order: copywiz_core::Order::Disk, ..small_chunks() });
}

#[test]
fn shared_queue() {
    run("queue", Options { queue: true, threads: 3, ..small_chunks() });
}

#[test]
fn single_file_into_directory() {
    let (src, dst) = (tmp("single-src"), tmp("single-dst"));
    make_tree(&src);
    fs::create_dir_all(&dst).unwrap();
    let s = copy(&src.join("a/small.txt"), &dst, &Options::default()).unwrap();
    assert!(s.ok());
    assert_eq!(fs::read(src.join("a/small.txt")).unwrap(), fs::read(dst.join("small.txt")).unwrap());
    cleanup(&src);
    cleanup(&dst);
}

#[test]
fn never_copies_onto_the_source() {
    let src = tmp("self-src");
    let file = src.join("a/small.txt");
    make_tree(&src);
    let before = fs::read(&file).unwrap();
    for pipeline in [false, true] {
        let opts = Options { pipeline, ..Options::default() };
        assert!(copy(&file, &file, &opts).is_err());
        assert!(copy(&file, &src.join("a"), &opts).is_err());
        for dst in [src.clone(), src.join("a"), src.join("a/new"), src.join("a/../new")] {
            assert!(copy(&src, &dst, &opts).is_err(), "{dst:?}");
        }
    }
    assert!(!src.join("a/new").exists());
    assert_eq!(fs::read(&file).unwrap(), before);
    cleanup(&src);
}

#[test]
fn hard_link_to_the_source_is_not_overwritten() {
    let (src, dst) = (tmp("alias-src"), tmp("alias-dst"));
    fs::create_dir_all(&src).unwrap();
    fs::create_dir_all(&dst).unwrap();
    for name in ["a", "b", "c"] {
        fs::write(src.join(name), name).unwrap();
        fs::hard_link(src.join(name), dst.join(name)).unwrap();
    }
    let s = copy(&src, &dst, &Options { allow_clone: false, ..Options::default() }).unwrap();
    assert_eq!(s.files_failed, 3, "{s:#?}");
    for name in ["a", "b", "c"] {
        assert_eq!(fs::read_to_string(src.join(name)).unwrap(), name);
    }
    cleanup(&src);
    cleanup(&dst);
}

#[test]
fn cancelled_copy_is_not_ok() {
    let (src, dst) = (tmp("cancel-src"), tmp("cancel-dst"));
    make_tree(&src);
    let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let s = copy(&src, &dst, &Options { cancel: Some(cancel), ..Options::default() }).unwrap();
    assert_eq!(s.files_copied, 0);
    assert!(!s.ok());
    cleanup(&src);
    cleanup(&dst);
}

#[cfg(unix)]
mod unix {
    use super::*;
    use copywiz_core::plan::Strategy;
    use std::os::unix::fs::{symlink, PermissionsExt};
    use std::sync::{Arc, Mutex};

    fn mode(p: &Path) -> u32 {
        fs::symlink_metadata(p).unwrap().permissions().mode() & 0o7777
    }

    fn set_mode(p: &Path, mode: u32) {
        fs::set_permissions(p, fs::Permissions::from_mode(mode)).unwrap();
    }

    #[test]
    fn links_at_the_destination_are_not_followed() {
        for pipeline in [false, true] {
            let root = tmp(&format!("links-{pipeline}"));
            let (src, dst, outside) = (root.join("src"), root.join("dst"), root.join("outside"));
            for d in [&src.join("sub"), &dst, &outside] {
                fs::create_dir_all(d).unwrap();
            }
            fs::write(src.join("sub/new"), "new").unwrap();
            fs::write(src.join("file"), "new").unwrap();
            fs::write(outside.join("victim"), "keep").unwrap();
            symlink(&outside, dst.join("sub")).unwrap();
            symlink(outside.join("victim"), dst.join("file")).unwrap();
            let s = copy(&src, &dst, &Options { pipeline, allow_clone: false, ..Options::default() }).unwrap();
            assert!(s.ok(), "{s:#?}");
            assert_eq!(fs::read_dir(&outside).unwrap().count(), 1);
            assert_eq!(fs::read_to_string(outside.join("victim")).unwrap(), "keep");
            assert_eq!(fs::read_to_string(dst.join("sub/new")).unwrap(), "new");
            assert_eq!(fs::read_to_string(dst.join("file")).unwrap(), "new");
            fs::remove_dir_all(&root).unwrap();
        }
    }

    #[test]
    fn copies_get_safe_permissions() {
        for strategy in [Strategy::Clone, Strategy::OsCopy, Strategy::Buffered, Strategy::Chunked] {
            let root = tmp(&format!("modes-{}", strategy.name()));
            let (src, dst) = (root.join("src"), root.join("dst"));
            fs::create_dir_all(src.join("private")).unwrap();
            fs::write(src.join("private/tool"), "x").unwrap();
            fs::write(root.join("secret"), "x").unwrap();
            symlink("secret", root.join("link")).unwrap();
            set_mode(&src.join("private/tool"), 0o6755);
            set_mode(&src.join("private"), 0o700);
            set_mode(&root.join("secret"), 0o600);

            // The folder must be private already while its files are being copied.
            let during = Arc::new(Mutex::new(0));
            let (seen, folder) = (during.clone(), dst.join("private"));
            let progress = Arc::new(move |_| *seen.lock().unwrap() = mode(&folder));
            let opts = Options { force_strategy: Some(strategy), progress: Some(progress), ..Options::default() };
            let s = copy(&src, &dst, &opts).unwrap();
            assert!(s.ok(), "{s:#?}");
            assert_eq!(*during.lock().unwrap(), 0o700);
            assert_eq!(mode(&dst.join("private/tool")), 0o755);
            assert_eq!(s.dropped.get("setuid_setgid_not_preserved"), Some(&1));

            // A link as the source: the copy gets the file's permissions, not the link's.
            let opts = Options { force_strategy: Some(strategy), ..Options::default() };
            assert!(copy(&root.join("link"), &root.join("copy"), &opts).unwrap().ok());
            assert_eq!(mode(&root.join("copy")), 0o600);
            fs::remove_dir_all(&root).unwrap();
        }
    }
}
