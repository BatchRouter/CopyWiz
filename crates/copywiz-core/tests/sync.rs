//! What a sync may and may not do to a destination that already holds files.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use copywiz_core::{sync, Options, SyncSummary};
use tempfile::TempDir;

/// An empty `src` and `dst` next to each other.
fn folders() -> (TempDir, PathBuf, PathBuf) {
    let root = tempfile::tempdir().unwrap();
    let (src, dst) = (root.path().join("src"), root.path().join("dst"));
    fs::create_dir(&src).unwrap();
    fs::create_dir(&dst).unwrap();
    (root, src, dst)
}

fn write(path: &Path, contents: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, contents).unwrap();
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap()
}

fn set_time(path: &Path, time: SystemTime) {
    fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(time))
        .unwrap();
}

fn at(seconds: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(1_600_000_000 + seconds)
}

fn names(folder: &Path) -> Vec<String> {
    let mut names: Vec<_> = fs::read_dir(folder)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

fn apply(src: &Path, dst: &Path) -> SyncSummary {
    sync(src, dst, false, &Options::default())
}

/// A link to a folder: a junction on Windows, which needs no special right.
fn link_folder(link: &Path, target: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
    #[cfg(windows)]
    assert!(std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .output()
        .unwrap()
        .status
        .success());
}

/// Run `change` once the first file is done, while later files still wait.
fn after_the_first_file(change: impl Fn() + Send + Sync + 'static) -> Options {
    let done = AtomicBool::new(false);
    Options {
        threads: 1,
        progress: Some(Arc::new(move |_| {
            if !done.swap(true, Relaxed) {
                change();
            }
        })),
        ..Options::default()
    }
}

#[test]
fn nothing_in_the_destination_is_removed() {
    let (_root, src, dst) = folders();
    write(&src.join("kept/new"), "new");
    write(&dst.join("extra"), "mine");
    write(&dst.join("kept/old/extra"), "mine too");
    fs::create_dir(dst.join("empty")).unwrap();
    let done = apply(&src, &dst);
    assert!(done.ok(), "{:?}", done.errors);
    assert_eq!(names(&dst), ["empty", "extra", "kept"]);
    assert_eq!(names(&dst.join("kept")), ["new", "old"]);
    assert_eq!(read(&dst.join("extra")), "mine");
    assert_eq!(read(&dst.join("kept/old/extra")), "mine too");
}

#[test]
fn another_time_alone_replaces_nothing_but_other_contents_do() {
    let (_root, src, dst) = folders();
    // As another file system would round it.
    for (name, from, to) in [("rounded", "same", "same"), ("changed", "new!", "old!")] {
        write(&src.join(name), from);
        write(&dst.join(name), to);
        set_time(&src.join(name), at(1));
        set_time(&dst.join(name), at(2));
    }
    let done = apply(&src, &dst);
    assert!(done.ok(), "{:?}", done.errors);
    assert_eq!(
        (
            done.files_unchanged,
            done.files_to_update,
            done.files_copied
        ),
        (1, 1, 1)
    );
    assert_eq!(read(&dst.join("changed")), "new!");
    assert_eq!(
        fs::metadata(dst.join("rounded"))
            .unwrap()
            .modified()
            .unwrap(),
        at(2)
    );

    // Equal size and time are taken as equal, unless the contents are asked for.
    write(&dst.join("changed"), "bad!");
    set_time(&dst.join("changed"), at(1));
    assert_eq!(apply(&src, &dst).files_to_copy, 0);
    let verified = sync(
        &src,
        &dst,
        false,
        &Options {
            verify: true,
            ..Options::default()
        },
    );
    assert!(verified.ok(), "{:?}", verified.errors);
    assert_eq!(
        (
            verified.files_copied,
            verified.verified_files,
            verified.verify_mismatches
        ),
        (1, 1, 0)
    );
    assert_eq!(read(&dst.join("changed")), "new!");
}

#[test]
fn links_in_the_destination_are_not_followed_or_replaced() {
    let (root, src, dst) = folders();
    let outside = root.path().join("outside");
    write(&outside.join("file"), "theirs");
    write(&src.join("folder/file"), "ours, longer");
    write(&src.join("other"), "other");
    link_folder(&dst.join("folder"), &outside);
    let done = apply(&src, &dst);
    assert!(!done.ok() && !done.plan_complete);
    assert_eq!(done.files_copied, 0);
    assert!(!dst.join("other").exists());
    assert_eq!(read(&outside.join("file")), "theirs");
    assert_eq!(names(&outside), ["file"]);
    assert!(fs::symlink_metadata(dst.join("folder"))
        .unwrap()
        .is_symlink());
}

#[cfg(unix)]
#[test]
fn a_link_to_a_file_in_the_destination_is_left_alone() {
    let (root, src, dst) = folders();
    write(&root.path().join("outside"), "theirs");
    write(&src.join("file"), "ours, longer");
    std::os::unix::fs::symlink(root.path().join("outside"), dst.join("file")).unwrap();
    assert!(!apply(&src, &dst).ok());
    assert_eq!(read(&root.path().join("outside")), "theirs");
    assert!(fs::symlink_metadata(dst.join("file")).unwrap().is_symlink());
}

#[test]
fn a_link_put_in_the_way_during_a_sync_is_not_followed() {
    let (root, src, dst) = folders();
    let outside = root.path().join("outside");
    fs::create_dir(&outside).unwrap();
    write(&src.join("a"), "a");
    write(&src.join("b/file"), "ours");
    let (folder, target) = (dst.join("b"), outside.clone());
    let opts = after_the_first_file(move || {
        fs::remove_dir(&folder).unwrap();
        link_folder(&folder, &target);
    });
    let done = sync(&src, &dst, false, &opts);
    assert_eq!(
        (done.files_copied, done.errors_total),
        (1, 1),
        "{:?}",
        done.errors
    );
    assert!(names(&outside).is_empty());
}

#[test]
fn what_appears_or_changes_during_a_sync_is_kept() {
    let (_root, src, dst) = folders();
    write(&src.join("a"), "a");
    write(&src.join("new"), "ours");
    write(&src.join("update"), "ours, longer");
    write(&dst.join("update"), "old");
    let folder = dst.clone();
    let opts = after_the_first_file(move || {
        write(&folder.join("new"), "somebody else's");
        write(&folder.join("update"), "edited meanwhile");
    });
    let done = sync(&src, &dst, false, &opts);
    assert_eq!(
        (done.files_copied, done.errors_total),
        (1, 2),
        "{:?}",
        done.errors
    );
    assert_eq!(read(&dst.join("new")), "somebody else's");
    assert_eq!(read(&dst.join("update")), "edited meanwhile");
    assert_eq!(names(&dst), ["a", "new", "update"]);
}

#[test]
fn a_source_that_changes_during_a_sync_replaces_nothing() {
    let (_root, src, dst) = folders();
    write(&src.join("a"), "a");
    write(&src.join("b"), "ours, longer");
    write(&dst.join("b"), "old");
    let file = src.join("b");
    let done = sync(
        &src,
        &dst,
        false,
        &after_the_first_file(move || write(&file, "still being written")),
    );
    assert_eq!(
        (done.files_copied, done.errors_total),
        (1, 1),
        "{:?}",
        done.errors
    );
    assert_eq!(read(&dst.join("b")), "old");
    assert_eq!(names(&dst), ["a", "b"]);
}

#[test]
fn a_cancelled_sync_leaves_the_files_it_did_not_reach() {
    let (_root, src, dst) = folders();
    write(&src.join("a"), "a");
    write(&src.join("b"), "ours, longer");
    write(&dst.join("b"), "old");
    let cancel = Arc::new(AtomicBool::new(false));
    let stop = cancel.clone();
    let mut opts = after_the_first_file(move || stop.store(true, Relaxed));
    opts.cancel = Some(cancel.clone());
    let done = sync(&src, &dst, false, &opts);
    assert!(!done.ok());
    assert_eq!(done.files_copied, 1);
    assert_eq!(read(&dst.join("b")), "old");
    assert_eq!(names(&dst), ["a", "b"]);

    // Cancelled before the plan is complete: nothing at all is written.
    let done = sync(&src, &dst, false, &opts);
    assert!(!done.ok() && !done.plan_complete);
    assert_eq!(read(&dst.join("b")), "old");
}

/// A copy that fails must leave the old file whole and no half copy beside it.
#[test]
fn a_failed_replacement_keeps_the_old_file() {
    let (_root, src, dst) = folders();
    write(&src.join("file"), "ours, longer");
    write(&dst.join("file"), "old");
    #[cfg(windows)]
    let _held = {
        use std::os::windows::fs::OpenOptionsExt;
        // Others may read, but not replace.
        fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(dst.join("file"))
            .unwrap()
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(src.join("file"), fs::Permissions::from_mode(0o0)).unwrap();
        if fs::read(src.join("file")).is_ok() {
            return; // Root reads it anyway.
        }
    }
    let done = apply(&src, &dst);
    assert!(!done.ok() && done.plan_complete);
    assert_eq!(done.files_copied, 0);
    assert_eq!(read(&dst.join("file")), "old");
    assert_eq!(names(&dst), ["file"]);
}

#[test]
fn read_only_files_are_updated_and_stay_read_only() {
    let (_root, src, dst) = folders();
    write(&src.join("file"), "ours, longer");
    write(&dst.join("file"), "old");
    for path in [src.join("file"), dst.join("file")] {
        let mut rights = fs::metadata(&path).unwrap().permissions();
        rights.set_readonly(true);
        fs::set_permissions(&path, rights).unwrap();
    }
    for copied in [1, 0] {
        let done = apply(&src, &dst);
        assert!(done.ok(), "{:?}", done.errors);
        assert_eq!(done.files_copied, copied);
        assert_eq!(read(&dst.join("file")), "ours, longer");
        assert!(fs::metadata(dst.join("file"))
            .unwrap()
            .permissions()
            .readonly());
    }
}

#[cfg(windows)]
#[test]
fn hidden_files_are_updated_and_stay_hidden() {
    use std::os::windows::fs::MetadataExt;
    let (_root, src, dst) = folders();
    write(&src.join("hidden"), "ours, longer");
    write(&src.join("shown"), "ours, longer");
    write(&dst.join("hidden"), "old");
    write(&dst.join("shown"), "old");
    for path in [src.join("hidden"), dst.join("hidden"), dst.join("shown")] {
        assert!(std::process::Command::new("attrib")
            .arg("+H")
            .arg(path)
            .status()
            .unwrap()
            .success());
    }
    let done = apply(&src, &dst);
    assert!(done.ok(), "{:?}", done.errors);
    assert_eq!(done.files_copied, 2);
    let hidden = |name| fs::metadata(dst.join(name)).unwrap().file_attributes() & 2 != 0;
    // The attributes come from the source, as with a copy.
    assert!(hidden("hidden") && !hidden("shown"));
    assert_eq!(read(&dst.join("hidden")), "ours, longer");
}

#[test]
fn paths_past_260_letters_are_synced() {
    let (_root, src, dst) = folders();
    let deep = Path::new(&"a".repeat(120))
        .join("b".repeat(120))
        .join("c".repeat(120));
    write(&src.join(&deep).join("file"), "ours");
    let done = apply(&src, &dst);
    assert!(done.ok(), "{:?}", done.errors);
    write(&src.join(&deep).join("file"), "ours, changed");
    let done = apply(&src, &dst);
    assert!(done.ok(), "{:?}", done.errors);
    assert_eq!(read(&dst.join(&deep).join("file")), "ours, changed");
    assert_eq!(apply(&src, &dst).files_to_copy, 0);
}

/// Two source names that differ only in case, into a destination that takes them as one.
#[cfg(windows)]
#[test]
fn names_that_differ_only_in_case_do_not_replace_each_other() {
    let (_root, src, dst) = folders();
    if !std::process::Command::new("fsutil")
        .args(["file", "setCaseSensitiveInfo"])
        .arg(&src)
        .arg("enable")
        .output()
        .is_ok_and(|o| o.status.success())
    {
        eprintln!("skipped: this system can't make a folder that tells upper and lower case apart");
        return;
    }
    write(&src.join("Name"), "first");
    // fsutil can report access denied and still exit successfully.
    // Verify the fixture before writing a second name for the same file.
    if src.join("name").try_exists().unwrap() {
        eprintln!("skipped: the source folder still treats Name and name as one file");
        return;
    }
    write(&src.join("name"), "second, longer");
    // Both new: one is written, the other refused.
    let done = apply(&src, &dst);
    assert_eq!(
        (done.files_copied, done.errors_total),
        (1, 1),
        "{:?}",
        done.errors
    );
    let first = read(&dst.join("name"));
    assert!(first == "first" || first == "second, longer");
    // One equals the destination file: nothing is written.
    let done = apply(&src, &dst);
    assert!(!done.ok() && !done.plan_complete);
    assert_eq!(read(&dst.join("name")), first);
    // Neither does.
    write(&dst.join("name"), "old");
    assert!(!apply(&src, &dst).plan_complete);
    assert_eq!(read(&dst.join("name")), "old");
}

/// Stands in for a destination without case where the file system has it: two names of one file.
#[cfg(unix)]
#[test]
fn names_that_differ_only_in_case_do_not_replace_each_other() {
    let (_root, src, dst) = folders();
    if fs::write(src.join("Name"), "first").is_err()
        || fs::File::create_new(src.join("name")).is_err()
    {
        return; // This disk takes them as one name.
    }
    write(&src.join("name"), "second, longer");
    // Sorted between Name and name. A distinct hard link must not make
    // the planner forget the first spelling when it reaches the second.
    write(&src.join("Other"), "third");
    write(&dst.join("name"), "old");
    fs::hard_link(dst.join("name"), dst.join("Name")).unwrap();
    fs::hard_link(dst.join("name"), dst.join("Other")).unwrap();
    let done = apply(&src, &dst);
    assert!(!done.ok() && !done.plan_complete);
    assert_eq!(read(&dst.join("name")), "old");
}

#[test]
fn a_hard_linked_destination_file_keeps_its_other_name_as_it_was() {
    let (root, src, dst) = folders();
    write(&src.join("file"), "ours, longer");
    write(&root.path().join("outside"), "old");
    fs::hard_link(root.path().join("outside"), dst.join("file")).unwrap();
    assert!(apply(&src, &dst).ok());
    assert_eq!(read(&dst.join("file")), "ours, longer");
    assert_eq!(read(&root.path().join("outside")), "old");
}

#[test]
fn folders_that_overlap_are_refused_under_any_name() {
    let (root, src, dst) = folders();
    write(&src.join("file"), "ours");
    fs::create_dir(src.join("inner")).unwrap();
    link_folder(&root.path().join("alias"), &src);
    link_folder(&dst.join("into"), &src);
    for (from, to) in [
        (src.clone(), src.clone()),
        (src.clone(), src.join("inner")),
        (src.clone(), src.join("new/deeper")),
        (src.clone(), root.path().to_path_buf()),
        (src.join("inner"), src.clone()),
        (src.clone(), root.path().join("alias")),
        (src.clone(), root.path().join("alias/new")),
        (src.clone(), dst.join("into")),
        (src.clone(), dst.join("missing/../../src")),
    ] {
        let done = apply(&from, &to);
        assert!(!done.ok() && !done.plan_complete, "{from:?} -> {to:?}");
    }
    assert_eq!(names(&src), ["file", "inner"]);
    assert!(names(&src.join("inner")).is_empty());
}

#[test]
fn links_in_the_source_are_skipped_and_a_linked_source_is_refused() {
    let (root, src, dst) = folders();
    let outside = root.path().join("outside");
    write(&outside.join("file"), "theirs");
    link_folder(&src.join("link"), &outside);
    let done = apply(&src, &dst);
    assert!(done.ok(), "{:?}", done.errors);
    assert_eq!(done.skipped, 1);
    assert!(names(&dst).is_empty());
    link_folder(&root.path().join("alias"), &src);
    assert!(!apply(&root.path().join("alias"), &dst).ok());
}
