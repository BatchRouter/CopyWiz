//! Pastes on a computer where no window can open.
#![cfg(target_os = "linux")]

use std::process::Command;

fn paste(variables: &[(&str, &str)]) -> (bool, String) {
    let folder = tempfile::tempdir().unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_copywiz-desktop"))
        .arg("--paste")
        .arg(folder.path())
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("XDG_CURRENT_DESKTOP")
        .envs(variables.iter().copied())
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&output.stderr).into_owned();
    (output.status.success(), said)
}

#[test]
fn the_reason_is_told_without_a_window() {
    let (worked, said) = paste(&[]);
    assert!(!worked);
    assert!(said.contains("does not contain files"), "{said}");
}

#[test]
fn an_old_clipboard_is_not_used_under_wayland() {
    let session = ("WAYLAND_DISPLAY", "copywiz-test-has-no-such-display");
    let (worked, said) = paste(&[session, ("XDG_CURRENT_DESKTOP", "KDE")]);
    assert!(!worked);
    assert!(said.contains("Nothing was pasted"), "{said}");
    let (_, said) = paste(&[session, ("XDG_CURRENT_DESKTOP", "ubuntu:GNOME")]);
    assert!(said.contains("does not contain files"), "{said}");
}
