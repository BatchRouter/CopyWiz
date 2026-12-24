//! Lets the file managers of this computer use CopyWiz when files are pasted.
//! Everything here can be undone, and only touches what CopyWiz made itself.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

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
    let this = std::env::current_exe().map_err(|error| error.to_string())?;
    let var = std::env::var_os;
    if let Some(image) = appimage(var("APPIMAGE"), var("APPDIR"), &this) {
        return Ok(image);
    }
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

/// The AppImage that `this` program runs from. It runs from a folder that is gone afterwards.
/// The variables also reach programs started from another AppImage, so the folder has to match.
fn appimage(image: Option<OsString>, folder: Option<OsString>, this: &Path) -> Option<PathBuf> {
    let folder = PathBuf::from(folder.filter(|folder| !folder.is_empty())?);
    let folder = std::fs::canonicalize(&folder).unwrap_or(folder);
    image
        .filter(|_| this.starts_with(folder))
        .map(PathBuf::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_appimage_of_another_program_is_not_used() {
        let used = |this: &str| {
            let (image, folder) = ("/apps/Copy.AppImage".into(), "/mount/copy".into());
            appimage(Some(image), Some(folder), Path::new(this))
        };
        assert_eq!(
            used("/mount/copy/usr/bin/copywiz-desktop"),
            Some("/apps/Copy.AppImage".into())
        );
        assert_eq!(used("/usr/bin/copywiz-desktop"), None);
    }
}
