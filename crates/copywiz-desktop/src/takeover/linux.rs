//! Nemo hands over Ctrl+V as well. The others only have a line in the menu for
//! this, because they do not let extensions near their keys.

use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

/// Every file of ours has this in it. Others are left alone.
const MARK: &str = "Made by CopyWiz";
const OFF: &str = "\"copywiz-desktop --take-over off\" removes this file.";

struct Part {
    /// The program that reads the file.
    manager: &'static str,
    path: PathBuf,
    text: String,
    script: bool,
}

/// In single quotes, for a shell.
fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

fn parts(data: &Path, program: &str) -> Vec<Part> {
    let command = quoted(program);
    let note = format!("# {MARK}. {OFF}\n");
    let entry = "Name=Paste with CopyWiz\nComment=Copy or move the files on the clipboard here\n";
    let part = |manager, path: &str, text, script| Part {
        manager,
        path: data.join(path),
        text,
        script,
    };
    vec![
        part(
            "nemo",
            "nemo/actions/copywiz-paste.nemo_action",
            format!(
                "{note}[Nemo Action]\n{entry}Exec={command} --paste %P\nIcon-Name=edit-paste\nSelection=none\nExtensions=any;\n"
            ),
            false,
        ),
        part(
            "nemo",
            "nemo-python/extensions/copywiz.py",
            include_str!("nemo.py").replace("\"@COPYWIZ@\"", &python(program)),
            false,
        ),
        part(
            "nautilus",
            "nautilus/scripts/Paste with CopyWiz",
            // For search results, recent files or a server, Nautilus leaves this in its own
            // folder. CopyWiz then gets the address and says that it cannot open that.
            format!(
                "#!/bin/sh\n{note}case $NAUTILUS_SCRIPT_CURRENT_URI in\nfile://*) folder=$PWD ;;\n*) folder=$NAUTILUS_SCRIPT_CURRENT_URI ;;\nesac\nexec {command} --paste \"$folder\"\n"
            ),
            true,
        ),
        part(
            "dolphin",
            "kio/servicemenus/copywiz-paste.desktop",
            format!(
                "{note}[Desktop Entry]\nType=Service\nMimeType=inode/directory;\nActions=paste\n\n[Desktop Action paste]\n{entry}Icon=edit-paste\nExec={} --paste %f\n",
                desktop_entry(program)
            ),
            true,
        ),
    ]
}

/// A string in Python.
fn python(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', r"\\").replace('"', "\\\""))
}

/// An argument in the `Exec` line of a desktop entry.
fn desktop_entry(text: &str) -> String {
    let mut inner = String::new();
    for c in text.chars() {
        match c {
            // One backslash for the argument, and each one twice for the line.
            '"' | '`' | '$' => inner.push_str(r"\\"),
            '\\' => inner.push_str(r"\\\"),
            '%' => inner.push('%'),
            _ => {}
        }
        inner.push(c);
    }
    format!("\"{inner}\"")
}

fn data() -> Result<PathBuf, String> {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".local/share")))
        .ok_or_else(|| "This account has no home folder.".into())
}

fn installed(manager: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|path| {
        std::env::split_paths(&path).any(|folder| folder.join(manager).is_file())
    })
}

fn ours(path: &Path) -> bool {
    fs::read_to_string(path).is_ok_and(|text| text.contains(MARK))
}

/// Python keeps a compiled copy next to an extension.
fn forget_compiled(path: &Path) {
    let (Some(folder), Some(name)) = (path.parent(), path.file_stem()) else {
        return;
    };
    let start = format!("{}.", name.to_string_lossy());
    for file in (fs::read_dir(folder.join("__pycache__"))
        .into_iter()
        .flatten())
    .flatten()
    {
        let name = file.file_name().to_string_lossy().into_owned();
        if name.starts_with(&start) && name.ends_with(".pyc") {
            let _ = fs::remove_file(file.path());
        }
    }
}

fn write(part: &Part) -> io::Result<()> {
    if fs::symlink_metadata(&part.path).is_ok() && !ours(&part.path) {
        return Err(io::Error::other("another file has this name"));
    }
    fs::create_dir_all(part.path.parent().unwrap_or(Path::new("/")))?;
    fs::write(&part.path, &part.text)?;
    let mode = if part.script { 0o755 } else { 0o644 };
    fs::set_permissions(&part.path, fs::Permissions::from_mode(mode))
}

fn set_in(
    data: &Path,
    program: &str,
    on: bool,
    found: impl Fn(&str) -> bool,
) -> Result<(), String> {
    let mut any = false;
    for part in parts(data, program) {
        let done = if on && found(part.manager) {
            any = true;
            write(&part)
        } else if !on && ours(&part.path) {
            forget_compiled(&part.path);
            fs::remove_file(&part.path)
        } else {
            Ok(())
        };
        done.map_err(|error| format!("Could not change {}: {error}.", part.path.display()))?;
    }
    if on && !any {
        return Err("CopyWiz knows Nemo, Nautilus and Dolphin, but Dolphin only outside a Wayland session. There is none to add it to.".into());
    }
    Ok(())
}

pub fn set(on: bool) -> Result<(), String> {
    let program = super::program()?;
    let program = program
        .to_str()
        .ok_or("The path of CopyWiz is not plain text.")?;
    let wayland = crate::paste::wayland();
    set_in(&data()?, program, on, |manager| {
        usable(manager, wayland) && installed(manager)
    })
}

/// In a Wayland session, the desktop of Dolphin hides the clipboard from CopyWiz.
fn usable(manager: &str, wayland: bool) -> bool {
    manager != "dolphin" || !wayland
}

pub fn is_on() -> bool {
    data().is_ok_and(|data| parts(&data, "").iter().any(|part| ours(&part.path)))
}

/// Nemo only runs extensions in Python when this part of it is installed.
fn nemo_runs_python() -> bool {
    let library = "nemo/extensions-3.0/libnemo-python.so";
    let folders = fs::read_dir("/usr/lib").into_iter().flatten().flatten();
    let folders = folders.map(|folder| folder.path());
    let common = ["/usr/lib", "/usr/lib64", "/usr/local/lib"].map(PathBuf::from);
    (folders.chain(common)).any(|folder| folder.join(library).is_file())
}

/// What it changes on this computer.
pub fn about() -> &'static str {
    if !installed("nemo") {
        "The right-click menu of your file manager gets \"Paste with CopyWiz\". Ctrl+V and dragging files stay with the file manager. In a Wayland session, Dolphin cannot use this."
    } else if nemo_runs_python() {
        "In Nemo, Ctrl+V uses CopyWiz, and the right-click menu gets \"Paste with CopyWiz\". Close all windows of Nemo once to start using it. Dragging files stays with Nemo."
    } else {
        "The right-click menu of Nemo gets \"Paste with CopyWiz\". Install python-nemo (nemo-python on some systems) to use it for Ctrl+V as well. Dragging files stays with Nemo."
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_can_be_turned_on_and_off_and_leaves_the_files_of_others_alone() {
        let area = tempfile::tempdir().unwrap();
        let data = area.path();
        let count = |data: &Path| {
            let parts = parts(data, "");
            parts.iter().filter(|part| part.path.exists()).count()
        };
        set_in(data, "/opt/copy wiz's/copywiz-desktop", true, |name| {
            name == "nemo"
        })
        .unwrap();
        assert_eq!(count(data), 2);
        let action =
            fs::read_to_string(data.join("nemo/actions/copywiz-paste.nemo_action")).unwrap();
        assert!(action.contains(r"Exec='/opt/copy wiz'\''s/copywiz-desktop' --paste %P"));
        set_in(data, "x", false, |_| false).unwrap();
        assert_eq!(count(data), 0);

        let script = data.join("nautilus/scripts/Paste with CopyWiz");
        fs::create_dir_all(script.parent().unwrap()).unwrap();
        fs::write(&script, "mine").unwrap();
        assert!(set_in(data, "x", true, |name| name == "nautilus").is_err());
        set_in(data, "x", false, |_| true).unwrap();
        assert_eq!(fs::read_to_string(&script).unwrap(), "mine");
        assert!(set_in(data, "x", true, |_| false).is_err());
    }

    #[test]
    fn dolphin_is_left_out_in_a_wayland_session() {
        let area = tempfile::tempdir().unwrap();
        let menu = area.path().join("kio/servicemenus/copywiz-paste.desktop");
        let on = |wayland| {
            set_in(area.path(), "x", true, |name| {
                name == "dolphin" && usable(name, wayland)
            })
        };
        assert!(on(true).is_err() && !menu.exists());
        assert!(on(false).is_ok() && menu.exists());
    }

    #[test]
    fn nautilus_only_pastes_into_the_folder_it_shows() {
        let area = tempfile::tempdir().unwrap();
        let home = area.path().join("my home");
        fs::create_dir(&home).unwrap();
        set_in(area.path(), "/bin/echo", true, |name| name == "nautilus").unwrap();
        let script = area.path().join("nautilus/scripts/Paste with CopyWiz");
        let shown = |address: &str| {
            let output = std::process::Command::new("sh")
                .arg(&script)
                .current_dir(&home)
                .env("NAUTILUS_SCRIPT_CURRENT_URI", address)
                .output()
                .unwrap();
            String::from_utf8(output.stdout).unwrap()
        };
        let local = format!("--paste {}\n", home.display());
        assert_eq!(shown("file:///some/my%20home"), local);
        for address in ["x-nautilus-search://1/", "recent:///", "sftp://host/a b"] {
            assert_eq!(shown(address), format!("--paste {address}\n"));
        }
    }

    #[test]
    fn unusual_paths_survive_the_rules_of_each_file() {
        assert_eq!(python(r#"/a "b"\c"#), r#""/a \"b\"\\c""#);
        assert_eq!(desktop_entry("/a b/$c%"), r#""/a b/\\$c%%""#);
    }
}
