//! Lets the file managers of this computer use CopyWiz when files are pasted.
//! Everything here can be undone, and only touches what CopyWiz made itself.

use std::path::PathBuf;

#[cfg(target_os = "linux")]
#[path = "takeover/linux.rs"]
mod system;
#[cfg(windows)]
#[path = "takeover/windows.rs"]
mod system;

pub use system::{about, is_on, set};

/// How a file manager should start CopyWiz. A command on the search path stays
/// the same after an update, so it goes first when it leads to this program.
fn program() -> Result<PathBuf, String> {
    // An AppImage runs from a folder that is gone afterwards.
    if let Some(image) = std::env::var_os("APPIMAGE") {
        return Ok(image.into());
    }
    let this = std::env::current_exe().map_err(|error| error.to_string())?;
    let real = |path: &PathBuf| std::fs::canonicalize(path).ok();
    let name = format!("copywiz-desktop{}", std::env::consts::EXE_SUFFIX);
    let command = std::env::var_os("PATH").and_then(|path| {
        std::env::split_paths(&path)
            .filter(|folder| folder.is_absolute())
            .map(|folder| folder.join(&name))
            .find(|file| real(file).is_some() && real(file) == real(&this))
    });
    Ok(command.unwrap_or(this))
}
