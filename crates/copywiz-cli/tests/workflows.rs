use std::fs;
use std::path::Path;
use std::process::{Command, Output};
use std::time::{Duration, UNIX_EPOCH};

use serde_json::Value;

fn run(directory: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_cwz"))
        .current_dir(directory)
        .args(args)
        .output()
        .unwrap()
}

fn summary(directory: &Path, args: &[&str], code: i32) -> Value {
    let output = run(directory, args);
    assert_eq!(output.status.code(), Some(code), "{output:?}");
    assert!(output.stderr.is_empty(), "{output:?}");
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn preview_sync_verify_and_repeat_over_an_existing_destination() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    fs::create_dir_all(root.join("-source/empty folder")).unwrap();
    fs::create_dir(root.join("-destination")).unwrap();
    fs::write(root.join("-source/new.txt"), b"new file").unwrap();
    fs::write(root.join("-source/updated.txt"), b"same len").unwrap();
    fs::write(root.join("-destination/updated.txt"), b"old copy").unwrap();
    fs::write(root.join("-destination/retained.txt"), b"keep me").unwrap();
    for path in ["-source/updated.txt", "-destination/updated.txt"] {
        fs::File::options()
            .write(true)
            .open(root.join(path))
            .unwrap()
            .set_times(
                fs::FileTimes::new().set_modified(UNIX_EPOCH + Duration::from_secs(1_600_000_000)),
            )
            .unwrap();
    }

    let metadata_only = summary(
        root,
        &[
            "sync",
            "--dry-run",
            "--json",
            "--",
            "-source",
            "-destination",
        ],
        0,
    );
    assert_eq!(metadata_only["files_unchanged"], 1);
    assert_eq!(metadata_only["files_to_copy"], 1);

    let preview = summary(
        root,
        &[
            "sync",
            "--dry-run",
            "--verify",
            "--json",
            "--",
            "-source",
            "-destination",
        ],
        0,
    );
    assert_eq!(preview["dry_run"], true);
    assert_eq!(preview["plan_complete"], true);
    assert_eq!(preview["files_to_copy"], 2);
    assert_eq!(preview["files_to_update"], 1);
    assert_eq!(preview["dirs_to_create"], 1);
    assert_eq!(preview["files_copied"], 0);
    assert_eq!(preview["changes"][0]["action"], "create");
    assert_eq!(preview["changes"][0]["path"], "new.txt");
    assert_eq!(preview["changes"][1]["action"], "update");
    assert_eq!(preview["changes"][1]["path"], "updated.txt");
    assert_eq!(
        fs::read(root.join("-destination/updated.txt")).unwrap(),
        b"old copy"
    );
    assert!(!root.join("-destination/new.txt").exists());
    assert!(!root.join("-destination/empty folder").exists());

    let args = [
        "sync",
        "--verify",
        "--json",
        "--",
        "-source",
        "-destination",
    ];
    let applied = summary(root, &args, 0);
    assert_eq!(applied["files_copied"], 2);
    assert_eq!(applied["verified_files"], 2);
    assert_eq!(applied["dirs_created"], 1);
    assert_eq!(
        fs::read(root.join("-destination/updated.txt")).unwrap(),
        b"same len"
    );
    assert_eq!(
        fs::read(root.join("-destination/new.txt")).unwrap(),
        b"new file"
    );
    assert_eq!(
        fs::read(root.join("-destination/retained.txt")).unwrap(),
        b"keep me"
    );
    assert!(root.join("-destination/empty folder").is_dir());

    let repeated = summary(root, &args, 0);
    assert_eq!(repeated["files_unchanged"], 2);
    assert_eq!(repeated["files_copied"], 0);
    assert_eq!(repeated["dirs_created"], 0);

    let missing = [
        "sync",
        "--dry-run",
        "--json",
        "--",
        "-source",
        "missing/nested",
    ];
    let preview = summary(root, &missing, 0);
    assert_eq!(preview["dirs_to_create"], 3);
    assert!(!root.join("missing").exists());
    let created = summary(
        root,
        &["sync", "--json", "--", "-source", "missing/nested"],
        0,
    );
    assert_eq!(created["dirs_created"], 3);
    assert!(root.join("missing/nested/empty folder").is_dir());
}

#[test]
fn rejects_conflicts_and_overlap_before_writing() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    fs::create_dir_all(root.join("source/folder")).unwrap();
    fs::create_dir(root.join("destination")).unwrap();
    fs::write(root.join("source/add.txt"), b"new").unwrap();
    fs::write(root.join("destination/folder"), b"conflict").unwrap();
    for (source, destination) in [
        ("source", "destination"),
        ("source", "source"),
        ("source", "source/child"),
        ("source/folder", "source"),
    ] {
        let report = summary(root, &["sync", "--json", source, destination], 1);
        assert_eq!(report["plan_complete"], false);
        assert_eq!(report["errors_total"], 1);
        assert_eq!(report["files_copied"], 0);
    }
    assert!(!root.join("source/child").exists());
    assert!(!root.join("destination/add.txt").exists());
    assert_eq!(
        fs::read(root.join("destination/folder")).unwrap(),
        b"conflict"
    );

    let nested_copy = run(root, &["copy", "--pipeline", "source", "source/child"]);
    assert_eq!(nested_copy.status.code(), Some(1));
    assert!(!root.join("source/child").exists());
    fs::hard_link(root.join("source/add.txt"), root.join("same-file.txt")).unwrap();
    let identical_copy = run(
        root,
        &[
            "copy",
            "--strategy",
            "buffered",
            "source/add.txt",
            "same-file.txt",
        ],
    );
    assert_eq!(identical_copy.status.code(), Some(1));
    assert_eq!(fs::read(root.join("source/add.txt")).unwrap(), b"new");
}

#[test]
fn help_literal_paths_progress_and_exit_codes() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    for command in ["copy", "sync", "media"] {
        let help = run(root, &[command, "--help"]);
        assert!(help.status.success());
        assert!(!help.stdout.is_empty());
        assert!(help.stderr.is_empty());
    }
    fs::write(root.join("-input"), b"payload").unwrap();
    let copied = run(
        root,
        &["copy", "--progress", "--json", "--", "-input", "-output"],
    );
    assert!(copied.status.success(), "{copied:?}");
    assert_eq!(
        serde_json::from_slice::<Value>(&copied.stdout).unwrap()["files_copied"],
        1
    );
    assert!(String::from_utf8_lossy(&copied.stderr).contains("files processed"));
    assert_eq!(fs::read(root.join("-output")).unwrap(), b"payload");
    assert_eq!(
        run(root, &["copy", "missing", "new"]).status.code(),
        Some(1)
    );
    assert_eq!(run(root, &["copy", "missing"]).status.code(), Some(2));
    assert_eq!(
        run(
            root,
            &["copy", "--chunk-mib", "17592186044416", "-input", "new"]
        )
        .status
        .code(),
        Some(2)
    );
}

#[test]
fn sync_shows_file_names_with_hidden_characters_as_escapes() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    fs::create_dir(root.join("source")).unwrap();
    // Both names are allowed by Windows too.
    fs::write(root.join("source/a\u{9b}b\u{202e}c"), b"x").unwrap();

    let text = run(root, &["sync", "--dry-run", "source", "destination"]);
    assert!(text.status.success(), "{text:?}");
    let text = String::from_utf8(text.stdout).unwrap();
    assert!(text.contains(r"create a\u{9b}b\u{202e}c"), "{text}");

    let json = run(
        root,
        &["sync", "--dry-run", "--json", "source", "destination"],
    );
    let json = String::from_utf8(json.stdout).unwrap();
    assert!(json.contains(r"a\u009bb"), "{json}");
    assert!(!json.contains('\u{9b}'), "{json}");
}
