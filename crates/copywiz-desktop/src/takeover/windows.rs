//! Adds a line to the right-click menu of Explorer, for this account only.
//! Windows has no setting for what Ctrl+V does.

use std::os::windows::ffi::OsStrExt;
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows_sys::Win32::System::Registry::{
    RegDeleteTreeW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ,
};

const CLASSES: &str = r"Software\Classes";
/// The empty part of a folder, and a folder itself.
const PLACES: [(&str, &str); 2] = [
    (r"Directory\Background\shell\CopyWiz", "%V"),
    (r"Directory\shell\CopyWiz", "%1"),
];

fn wide(text: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain([0]).collect()
}

fn write(key: &str, name: &str, value: &str) -> Result<(), u32> {
    let (key, name, value) = (wide(key), wide(name), wide(value));
    let size = std::mem::size_of_val(value.as_slice()) as u32;
    // All three strings end with a zero and live until the call returns.
    let status = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            REG_SZ,
            value.as_ptr().cast(),
            size,
        )
    };
    if status == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(status)
    }
}

fn set_in(classes: &str, program: &str, on: bool) -> Result<(), u32> {
    for (place, folder) in PLACES {
        let key = format!(r"{classes}\{place}");
        if on {
            write(&key, "MUIVerb", "Paste with CopyWiz")?;
            write(&key, "Icon", program)?;
            let command = format!("\"{program}\" --paste \"{folder}\"");
            write(&format!(r"{key}\command"), "", &command)?;
        } else {
            let key = wide(&key);
            let status = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, key.as_ptr()) };
            if status != ERROR_SUCCESS && status != ERROR_FILE_NOT_FOUND {
                return Err(status);
            }
        }
    }
    Ok(())
}

fn is_on_in(classes: &str) -> bool {
    let key = wide(format!(r"{classes}\{}\command", PLACES[0].0));
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            wide("").as_ptr(),
            RRF_RT_REG_SZ,
            null_mut(),
            null_mut(),
            null_mut(),
        )
    };
    status == ERROR_SUCCESS
}

pub fn set(on: bool) -> Result<(), String> {
    let program = super::program()?;
    set_in(CLASSES, &program.to_string_lossy(), on)
        .map_err(|code| format!("Windows did not save the change (error {code})."))
}

pub fn is_on() -> bool {
    is_on_in(CLASSES)
}

/// What it changes on this computer.
pub fn about() -> &'static str {
    "The right-click menu of folders in Explorer gets \"Paste with CopyWiz\". On Windows 11 it is under \"Show more options\". Ctrl+V and dragging files stay with Windows."
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_menu_lines_can_be_added_and_removed() {
        let classes = format!(r"Software\CopyWiz test {}", std::process::id());
        assert!(!is_on_in(&classes));
        set_in(
            &classes,
            r"C:\Program Files\CopyWiz\copywiz-desktop.exe",
            true,
        )
        .unwrap();
        assert!(is_on_in(&classes));
        set_in(&classes, "", false).unwrap();
        assert!(!is_on_in(&classes));
        set_in(&classes, "", false).unwrap();
        let key = wide(&classes);
        unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, key.as_ptr()) };
    }
}
