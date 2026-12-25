//! End-to-end: copy a tree with every strategy and check bytes + timestamps survive.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use copywiz_core::{copy, plan::Strategy, Options};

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
fn hard_link_to_another_source_file_is_replaced() {
    let mut runs: Vec<Options> = [Strategy::OsCopy, Strategy::Buffered, Strategy::Chunked]
        .map(|s| Options { force_strategy: Some(s), ..Options::default() })
        .into();
    runs.push(Options { allow_clone: false, verify: true, ..Options::default() });
    runs.push(Options { allow_clone: false, pipeline: true, ..Options::default() });
    runs.push(Options::default());
    for opts in runs {
        let root = tmp("shifted");
        let (src, dst) = (root.join("src"), root.join("dst"));
        fs::create_dir_all(&src).unwrap();
        fs::create_dir_all(&dst).unwrap();
        for i in 1..=4 {
            fs::write(src.join(format!("f{i}")), format!("content{i}")).unwrap();
        }
        // As in a folder of links made before the log files moved up one number.
        for i in 1..=3 {
            fs::hard_link(src.join(format!("f{}", i + 1)), dst.join(format!("f{i}"))).unwrap();
        }
        // Two names for one file, where the source has two files.
        for name in ["x", "y"] {
            fs::write(src.join(name), name).unwrap();
        }
        fs::write(dst.join("x"), "old").unwrap();
        fs::hard_link(dst.join("x"), dst.join("y")).unwrap();
        let s = copy(&src, &dst, &opts).unwrap();
        assert!(s.ok(), "{s:#?}");
        for i in 1..=4 {
            for folder in [&src, &dst] {
                assert_eq!(fs::read_to_string(folder.join(format!("f{i}"))).unwrap(), format!("content{i}"));
            }
        }
        for name in ["x", "y"] {
            assert_eq!(fs::read_to_string(dst.join(name)).unwrap(), name);
        }
        fs::remove_dir_all(&root).unwrap();
    }
}

#[test]
fn a_folder_is_not_copied_over_itself_from_inside() {
    let root = tmp("nested");
    fs::create_dir_all(root.join("sub/sub")).unwrap();
    fs::write(root.join("sub/x"), "keep").unwrap();
    fs::write(root.join("sub/sub/x"), "new").unwrap();
    assert!(copy(&root.join("sub"), &root, &Options::default()).is_err());
    assert_eq!(fs::read_to_string(root.join("sub/x")).unwrap(), "keep");
    // Nothing is in the way of this one.
    assert!(copy(&root.join("sub/sub"), &root, &Options::default()).unwrap().ok());
    assert_eq!(fs::read_to_string(root.join("x")).unwrap(), "new");
    // Through a folder that doesn't exist yet, the path leads back into the source.
    fs::create_dir(root.join("sub/empty")).unwrap();
    for back in ["nope/../sub", "nope/../sub/new", "nope/../sub/empty"] {
        for pipeline in [false, true] {
            let opts = Options { pipeline, allow_clone: false, ..Options::default() };
            assert!(copy(&root.join("sub"), &root.join(back), &opts).is_err());
            assert_eq!(fs::read_to_string(root.join("sub/x")).unwrap(), "keep");
            assert!(!root.join("sub/new").exists() && root.join("sub/empty").exists());
            let _ = fs::remove_dir(root.join("nope"));
        }
    }
    // Beside the destination, not inside it.
    fs::create_dir(root.join("beside")).unwrap();
    assert!(copy(&root.join("beside/../sub"), &root.join("beside"), &Options::default()).unwrap().ok());
    assert_eq!(fs::read_to_string(root.join("beside/sub/x")).unwrap(), "new");
    // A refused copy leaves nothing behind in the source.
    assert!(copy(&root.join("sub"), &root.join("sub/a/b/c"), &Options::default()).is_err());
    assert!(!root.join("sub/a").exists());
    fs::remove_dir_all(&root).unwrap();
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
    fn a_link_in_the_folder_a_file_goes_into_is_not_followed() {
        for strategy in [Strategy::Clone, Strategy::OsCopy, Strategy::Buffered, Strategy::Chunked] {
            let root = tmp(&format!("file-link-{}", strategy.name()));
            fs::create_dir_all(root.join("dst")).unwrap();
            for name in ["f", "g"] {
                fs::write(root.join(name), "new").unwrap();
            }
            fs::write(root.join("victim"), "keep").unwrap();
            symlink(root.join("victim"), root.join("dst/f")).unwrap();
            symlink(root.join("nothing"), root.join("dst/g")).unwrap();
            let opts = Options { force_strategy: Some(strategy), ..Options::default() };
            for name in ["f", "g"] {
                assert!(copy(&root.join(name), &root.join("dst"), &opts).unwrap().ok());
                assert_eq!(fs::read_to_string(root.join("dst").join(name)).unwrap(), "new");
            }
            assert_eq!(fs::read_to_string(root.join("victim")).unwrap(), "keep");
            assert!(!root.join("nothing").exists());
            fs::remove_dir_all(&root).unwrap();
        }
    }

    #[test]
    fn an_unreadable_source_keeps_the_old_copy() {
        for strategy in [Strategy::Clone, Strategy::OsCopy, Strategy::Buffered, Strategy::Chunked] {
            let root = tmp(&format!("unreadable-{}", strategy.name()));
            fs::create_dir_all(root.join("dst")).unwrap();
            // Fails to open for root as well, unlike a file without read permission.
            symlink(root.join("nothing"), root.join("f")).unwrap();
            fs::write(root.join("dst/f"), "old").unwrap();
            fs::write(root.join("old"), "old").unwrap();
            let opts = Options { force_strategy: Some(strategy), retries: 0, ..Options::default() };
            for target in ["old", "dst"] {
                assert!(!copy(&root.join("f"), &root.join(target), &opts).unwrap().ok());
            }
            assert_eq!(fs::read_to_string(root.join("old")).unwrap(), "old");
            assert_eq!(fs::read_to_string(root.join("dst/f")).unwrap(), "old");
            fs::remove_dir_all(&root).unwrap();
        }
    }

    #[test]
    fn a_named_link_stays_and_its_file_is_replaced() {
        for strategy in [Strategy::Clone, Strategy::OsCopy, Strategy::Buffered, Strategy::Chunked] {
            let root = tmp(&format!("named-link-{}", strategy.name()));
            fs::create_dir_all(root.join("real")).unwrap();
            fs::write(root.join("new"), "new").unwrap();
            fs::write(root.join("real/file"), "old").unwrap();
            symlink("real/file", root.join("link")).unwrap();
            symlink("link", root.join("chain")).unwrap();
            symlink("real/none", root.join("dangling")).unwrap();
            symlink("missing/none", root.join("nowhere")).unwrap();
            symlink("loop", root.join("loop")).unwrap();
            symlink("new", root.join("back")).unwrap();
            let opts = Options { force_strategy: Some(strategy), ..Options::default() };
            let run = |from: &Path, to: &str| copy(from, &root.join(to), &opts);
            let read = |name: &str| fs::read_to_string(root.join(name)).unwrap();

            // Reading this one at its start fails, for root as well.
            let mem = Path::new("/proc/self/mem");
            if mem.exists() && strategy != Strategy::Chunked {
                assert!(!run(mem, "chain").unwrap().ok());
                assert_eq!(read("real/file"), "old");
            }
            for (to, real) in [("chain", "real/file"), ("dangling", "real/none")] {
                assert!(run(&root.join("new"), to).unwrap().ok());
                assert!(!fs::symlink_metadata(root.join(real)).unwrap().is_symlink());
                assert_eq!(read(real), "new");
            }
            assert!(!run(&root.join("new"), "nowhere").unwrap().ok());
            assert!(!run(&root.join("new"), "loop").unwrap().ok());
            assert!(run(&root.join("new"), "back").is_err());
            assert_eq!(read("new"), "new");
            for (link, to) in [("link", "real/file"), ("chain", "link"), ("dangling", "real/none"), ("nowhere", "missing/none"), ("loop", "loop"), ("back", "new")] {
                assert_eq!(fs::read_link(root.join(link)).unwrap(), Path::new(to));
            }
            assert_eq!(names(&root), ["back", "chain", "dangling", "link", "loop", "new", "nowhere", "real"]);
            assert_eq!(names(&root.join("real")), ["file", "none"]);

            // Only root can replace the file now. Nobody may damage it.
            set_mode(&root.join("real"), 0o555);
            fs::write(root.join("new"), "newer").unwrap();
            let done = run(&root.join("new"), "link").unwrap().ok();
            assert_eq!(read("real/file"), if done { "newer" } else { "new" });
            assert_eq!(names(&root.join("real")), ["file", "none"]);
            set_mode(&root.join("real"), 0o755);
            fs::remove_dir_all(&root).unwrap();
        }
    }

    #[test]
    fn a_stop_leaves_a_named_link_and_its_file() {
        use copywiz_core::Live;
        let (src, link, _) = big_file("named-link-stop");
        let real = link.with_file_name("real");
        symlink("real", &link).unwrap();
        for strategy in [Strategy::Clone, Strategy::OsCopy, Strategy::Buffered, Strategy::Chunked] {
            fs::write(&real, "old").unwrap();
            let live = Arc::new(Live::default());
            let opts = Options { force_strategy: Some(strategy), live: Some(live.clone()), ..Options::default() };
            std::thread::scope(|scope| {
                let copy = scope.spawn(|| copy(&src, &link, &opts).unwrap());
                while live.bytes().0 == 0 && !copy.is_finished() {
                    std::hint::spin_loop();
                }
                live.stop();
                // A very fast disk can finish first.
                assert!(copy.join().unwrap().ok() || fs::read(&real).unwrap() == b"old", "{strategy:?}");
            });
            assert_eq!(fs::read_link(&link).unwrap(), Path::new("real"));
            assert_eq!(names(src.parent().unwrap()), ["big", "copy", "real"]);
        }
        cleanup(src.parent().unwrap());
    }

    #[test]
    fn a_pipe_or_socket_at_the_destination_is_not_removed() {
        let root = tmp("special");
        fs::create_dir_all(root.join("dst")).unwrap();
        fs::write(root.join("f"), "data").unwrap();
        let _socket = std::os::unix::net::UnixListener::bind(root.join("dst/f")).unwrap();
        assert!(!copy(&root.join("f"), &root.join("dst"), &Options::default()).unwrap().ok());
        assert!(fs::symlink_metadata(root.join("dst/f")).is_ok_and(|m| !m.is_file()));

        let pipe = root.join("pipe");
        assert!(std::process::Command::new("mkfifo").arg(&pipe).status().unwrap().success());
        let reader = std::thread::spawn({
            let pipe = pipe.clone();
            move || fs::read(pipe).unwrap()
        });
        let opts = Options { preserve_times: false, preserve_owner: false, ..Options::default() };
        assert!(copy(&root.join("f"), &pipe, &opts).unwrap().ok());
        assert!(!fs::symlink_metadata(&pipe).unwrap().is_file());
        assert_eq!(reader.join().unwrap(), b"data");
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_file_in_the_way_of_a_folder_is_left_alone() {
        for pipeline in [false, true] {
            let root = tmp(&format!("in-the-way-{pipeline}"));
            let (src, dst) = (root.join("src"), root.join("dst"));
            fs::create_dir_all(src.join("x")).unwrap();
            fs::create_dir_all(&dst).unwrap();
            fs::write(src.join("k"), "secret").unwrap();
            set_mode(&src.join("k"), 0o600);
            fs::hard_link(src.join("k"), dst.join("x")).unwrap();
            assert!(!copy(&src, &dst, &Options { pipeline, ..Options::default() }).unwrap().ok());
            assert_eq!(mode(&src.join("k")), 0o600);
            assert_eq!(fs::read_to_string(dst.join("x")).unwrap(), "secret");

            // A link to a folder can't be copied as a file.
            symlink("src", root.join("l")).unwrap();
            assert!(copy(&root.join("l"), &dst.join("k"), &Options::default()).is_err());
            assert_eq!(fs::read_to_string(dst.join("k")).unwrap(), "secret");
            fs::remove_dir_all(&root).unwrap();
        }
    }

    #[test]
    fn links_replace_old_files_only_in_a_full_copy() {
        let root = tmp("link-step");
        let (src, dst) = (root.join("src"), root.join("dst"));
        fs::create_dir_all(&src).unwrap();
        fs::create_dir_all(dst.join("dir-link")).unwrap();
        fs::write(src.join("a"), "new").unwrap();
        fs::hard_link(src.join("a"), src.join("b")).unwrap();
        symlink("a", src.join("l")).unwrap();
        symlink("a", src.join("dir-link")).unwrap();
        for name in ["a", "b", "l"] {
            fs::write(dst.join(name), format!("old {name}")).unwrap();
        }
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(true));
        assert!(!copy(&src, &dst, &Options { cancel: Some(cancel), ..Options::default() }).unwrap().ok());
        for name in ["a", "b", "l"] {
            assert_eq!(fs::read_to_string(dst.join(name)).unwrap(), format!("old {name}"));
        }
        // Twice: the second run finds the links of the first.
        for _ in 0..2 {
            let s = copy(&src, &dst, &Options::default()).unwrap();
            assert!(s.ok(), "{s:#?}");
            for name in ["a", "b", "l", "dir-link"] {
                assert_eq!(fs::read_to_string(dst.join(name)).unwrap(), "new");
            }
            assert_eq!(fs::read_link(dst.join("l")).unwrap(), Path::new("a"));
            assert_eq!(fs::read_dir(&dst).unwrap().count(), 4);
        }
        fs::remove_dir_all(&root).unwrap();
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

fn big_file(name: &str) -> (PathBuf, PathBuf, Vec<u8>) {
    let root = tmp(name);
    fs::create_dir_all(&root).unwrap();
    let data: Vec<u8> = (0..70_000_000u32).map(|i| (i ^ (i >> 11)) as u8).collect();
    fs::write(root.join("big"), &data).unwrap();
    (root.join("big"), root.join("copy"), data)
}

#[test]
fn a_big_file_reports_its_bytes_while_it_is_copied() {
    use copywiz_core::{CopyStrategy::*, Live};
    let (src, dst, data) = big_file("live");
    for (strategy, verify) in [(OsCopy, false), (Buffered, false), (Buffered, true), (Chunked, false), (Chunked, true)] {
        let live = std::sync::Arc::new(Live::default());
        // Waiting before the first byte makes sure that this thread sees the copy half done.
        live.pause();
        let opts = Options { force_strategy: Some(strategy), verify, allow_clone: false, live: Some(live.clone()), ..Options::default() };
        std::thread::scope(|scope| {
            let copy = scope.spawn(|| copywiz_core::copy(&src, &dst, &opts).unwrap());
            // The file is counted a moment before its bytes.
            while live.files().1 == 0 || live.bytes().1 == 0 {
                assert!(!copy.is_finished(), "{strategy:?} {verify}");
                std::thread::yield_now();
            }
            let before = (live.bytes(), live.files());
            let mut parts = std::collections::BTreeSet::new();
            // A check that fails while the copy waits would wait for it forever.
            live.resume();
            while !copy.is_finished() {
                parts.insert(live.bytes().0);
                std::thread::yield_now();
            }
            assert!(copy.join().unwrap().ok(), "{strategy:?} {verify}");
            assert_eq!(before, ((0, data.len() as u64), (0, 1)));
            // The system copy of macOS moves a file in one go.
            let steps = parts.iter().any(|&bytes| 0 < bytes && bytes < data.len() as u64);
            assert!(steps || cfg!(target_os = "macos"), "{strategy:?} {verify}: {parts:?}");
        });
        assert_eq!((live.bytes().0, live.files().0), (data.len() as u64, 1), "{strategy:?} {verify}");
        assert_eq!(live.current(), src);
        assert!(fs::read(&dst).unwrap() == data);
        fs::remove_file(&dst).unwrap();
    }
    cleanup(src.parent().unwrap());
}

#[test]
fn a_big_file_can_be_stopped_halfway() {
    use copywiz_core::{CopyStrategy::*, Live};
    let (src, dst, _) = big_file("halfway");
    for strategy in [OsCopy, Buffered, Chunked] {
        fs::write(&dst, "old").unwrap();
        let live = std::sync::Arc::new(Live::default());
        let opts = Options { force_strategy: Some(strategy), allow_clone: false, live: Some(live.clone()), ..Options::default() };
        std::thread::scope(|scope| {
            let copy = scope.spawn(|| copywiz_core::copy(&src, &dst, &opts).unwrap());
            while live.bytes().0 == 0 && !copy.is_finished() {
                std::thread::yield_now();
            }
            live.stop();
            let summary = copy.join().unwrap();
            // A very fast disk can finish first.
            if !summary.ok() {
                assert_eq!((summary.files_copied, summary.files_failed, summary.errors_total), (0, 0, 0), "{strategy:?}");
                assert_eq!(live.bytes().0, 0);
                assert_eq!(fs::read(&dst).unwrap(), b"old", "{strategy:?} changed the old file");
                assert_eq!(names(src.parent().unwrap()), ["big", "copy"], "{strategy:?} left a half-finished file");
            }
        });
        let _ = fs::remove_file(&dst);
    }
    cleanup(src.parent().unwrap());
}

// The system copy follows a large file in steps, and a file can grow between two of them.
#[test]
fn a_file_that_grows_during_a_followed_copy_is_copied_whole() {
    use copywiz_core::{CopyStrategy, Live};
    use std::io::Write;
    let (src, dst, _) = big_file("followed");
    for verify in [false, true] {
        let live = std::sync::Arc::new(Live::default());
        let opts = Options { force_strategy: Some(CopyStrategy::OsCopy), verify, live: Some(live.clone()), ..Options::default() };
        std::thread::scope(|scope| {
            let copy = scope.spawn(|| copywiz_core::copy(&src, &dst, &opts).unwrap());
            while live.bytes().0 == 0 && !copy.is_finished() {
                std::hint::spin_loop();
            }
            live.pause();
            let grown = fs::File::options().append(true).open(&src).and_then(|mut file| file.write_all(b"more"));
            // A very fast disk can finish first.
            let halfway = live.bytes().0 < 70_000_000;
            live.resume();
            assert!(copy.join().unwrap().ok());
            // Windows lets nobody write to a file while it copies it (ERROR_SHARING_VIOLATION).
            assert!(grown.is_ok() || cfg!(windows) && grown.as_ref().unwrap_err().raw_os_error() == Some(32), "{grown:?}");
            assert!(!halfway || fs::read(&src).unwrap() == fs::read(&dst).unwrap(), "the end is missing");
        });
    }
    cleanup(src.parent().unwrap());
}

/// Every name in a folder, sorted.
fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    names.sort();
    names
}

// A file system that does not tell two names apart cannot be had in a test. Instead, the name of
// the second file is made to lead to the first copy while the run is going on.
#[cfg(unix)]
#[test]
fn a_second_name_for_the_same_target_replaces_nothing() {
    for existed in [false, true] {
        for strategy in [Strategy::Clone, Strategy::OsCopy, Strategy::Buffered, Strategy::Chunked] {
            for link in [false, true] {
                let root = tmp(&format!("one-name-{existed}-{}-{link}", strategy.name()));
                let (src, dst) = (root.join("src"), root.join("dst"));
                fs::create_dir_all(&src).unwrap();
                fs::write(src.join("a"), "from a").unwrap();
                if link {
                    std::os::unix::fs::symlink("a", src.join("b")).unwrap();
                } else {
                    fs::write(src.join("b"), "from b").unwrap();
                }
                if existed {
                    fs::create_dir_all(&dst).unwrap();
                }
                let out = dst.clone();
                let progress = std::sync::Arc::new(move |p: copywiz_core::Progress| {
                    if p.files_done == 1 {
                        let (first, second) = if out.join("a").exists() { ("a", "b") } else { ("b", "a") };
                        fs::hard_link(out.join(first), out.join(second)).unwrap();
                    }
                });
                let opts = Options { force_strategy: Some(strategy), threads: 1, queue: true, progress: Some(progress), ..Options::default() };
                let s = copy(&src, &dst, &opts).unwrap();
                assert!(!s.ok(), "{s:#?}");
                assert_eq!(s.errors_total, 1, "{s:#?}");
                // Both names still hold the first copy, and nothing else is left.
                assert_eq!(names(&dst), ["a", "b"]);
                let kept = fs::read_to_string(dst.join("a")).unwrap();
                assert_eq!(fs::read_to_string(dst.join("b")).unwrap(), kept);
                assert!(kept == "from a" || kept == "from b" && !link, "{kept}");
                fs::remove_dir_all(&root).unwrap();
            }
        }
    }
}

// Reading /proc/self/mem at its start fails, for root as well.
#[cfg(target_os = "linux")]
#[test]
fn a_failed_copy_leaves_the_old_file_and_nothing_else() {
    for strategy in [Strategy::Clone, Strategy::OsCopy, Strategy::Buffered] {
        let root = tmp(&format!("read-error-{}", strategy.name()));
        fs::create_dir_all(root.join("dst")).unwrap();
        fs::write(root.join("dst/mem"), "old").unwrap();
        let opts = Options { force_strategy: Some(strategy), ..Options::default() };
        for target in ["dst", "new"] {
            assert!(!copy(Path::new("/proc/self/mem"), &root.join(target), &opts).unwrap().ok());
        }
        assert_eq!(fs::read_to_string(root.join("dst/mem")).unwrap(), "old");
        assert_eq!(names(&root), ["dst"]);
        assert_eq!(names(&root.join("dst")), ["mem"]);
        fs::remove_dir_all(&root).unwrap();
    }
}

#[test]
fn a_file_that_grows_after_the_scan_is_copied_whole() {
    let root = tmp("grown");
    let (src, dst) = (root.join("src"), root.join("dst"));
    fs::create_dir_all(&src).unwrap();
    for name in ["a", "b"] {
        fs::write(src.join(name), "start").unwrap();
    }
    let (from, to) = (src.clone(), dst.clone());
    let progress = std::sync::Arc::new(move |p: copywiz_core::Progress| {
        if p.files_done == 1 {
            let later = if to.join("a").exists() { "b" } else { "a" };
            fs::write(from.join(later), "start and more").unwrap();
        }
    });
    let opts = Options { force_strategy: Some(Strategy::Chunked), threads: 1, queue: true, progress: Some(progress), ..Options::default() };
    assert!(copy(&src, &dst, &opts).unwrap().ok());
    for name in ["a", "b"] {
        assert_eq!(fs::read(src.join(name)).unwrap(), fs::read(dst.join(name)).unwrap());
    }
    fs::remove_dir_all(&root).unwrap();
}

#[cfg(unix)]
#[test]
fn folders_that_were_there_keep_their_rights() {
    use std::os::unix::fs::PermissionsExt;
    let set = |p: &Path, mode| fs::set_permissions(p, fs::Permissions::from_mode(mode)).unwrap();
    let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
    for pipeline in [false, true] {
        let root = tmp(&format!("kept-rights-{pipeline}"));
        let (src, dst) = (root.join("src"), root.join("dst"));
        for dir in [src.join("sub"), src.join("new"), dst.join("sub")] {
            fs::create_dir_all(dir).unwrap();
        }
        for dir in [&src, &src.join("sub"), &src.join("new")] {
            set(dir, 0o755);
        }
        for dir in [&dst, &dst.join("sub")] {
            set(dir, 0o700);
        }
        let s = copy(&src, &dst, &Options { pipeline, ..Options::default() }).unwrap();
        assert!(s.ok(), "{s:#?}");
        assert_eq!((mode(&dst), mode(&dst.join("sub")), mode(&dst.join("new"))), (0o700, 0o700, 0o755));
        fs::remove_dir_all(&root).unwrap();
    }
}

// As in a second copy of a tree of read-only folders.
#[cfg(unix)]
#[test]
fn a_file_in_a_read_only_folder_is_replaced() {
    use std::os::unix::fs::PermissionsExt;
    let set = |p: &Path, mode| fs::set_permissions(p, fs::Permissions::from_mode(mode)).unwrap();
    let root = tmp("read-only-folder");
    let (src, dst) = (root.join("src"), root.join("dst"));
    for dir in [src.join("sub"), dst.join("sub")] {
        fs::create_dir_all(dir).unwrap();
    }
    fs::write(src.join("sub/f"), "new").unwrap();
    fs::write(dst.join("sub/f"), "old").unwrap();
    set(&dst.join("sub/f"), 0o444);
    set(&dst.join("sub"), 0o555);
    let s = copy(&src, &dst, &Options::default()).unwrap();
    assert!(s.ok(), "{s:#?}");
    assert_eq!(fs::read_to_string(dst.join("sub/f")).unwrap(), "new");
    assert_eq!(fs::metadata(dst.join("sub")).unwrap().permissions().mode() & 0o777, 0o555);
    assert_eq!(names(&dst.join("sub")), ["f"]);
    set(&dst.join("sub"), 0o755);
    fs::remove_dir_all(&root).unwrap();
}

#[cfg(unix)]
#[test]
fn a_device_is_not_a_source() {
    let dst = tmp("device");
    assert!(copy(Path::new("/dev/null"), &dst, &Options::default()).is_err());
    assert!(!dst.exists());
}
