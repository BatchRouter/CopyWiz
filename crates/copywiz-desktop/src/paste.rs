//! Pastes the files on the clipboard into a folder, for file managers that
//! leave it to CopyWiz.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, TryRecvError};
use std::time::Duration;

use eframe::egui::{self, Ui};
use filewiz::file_ops::{self, Operation};
use wiz_ui::Product;

const LOST: &str = "The copy stopped without saying why.";

struct Paste {
    card: filewiz::Card,
    result: Receiver<Result<String, String>>,
    running: bool,
}

impl Paste {
    fn end(&mut self, result: Result<String, String>) {
        self.running = false;
        if let Err(why) = result {
            // The person knows about a stop.
            if !why.starts_with("Stopped.") {
                self.card.fail(why);
            }
        }
    }
}

/// Returns when it is done. There is only a window when it takes a moment or
/// goes wrong.
pub fn run(folder: &Path, icon: egui::IconData) -> Result<(), String> {
    let destination = std::path::absolute(folder).map_err(|error| error.to_string())?;
    let (sender, result) = mpsc::channel();
    let mut paste = Paste {
        card: filewiz::Card::default(),
        result,
        running: true,
    };
    let progress = paste.card.follow();
    let worker = std::thread::spawn(move || {
        let result = check_clipboard().and_then(|()| {
            file_ops::perform_with(owner(), Operation::Paste { destination }, &progress)
        });
        let _ = sender.send(result.clone());
        result
    });
    while paste.running && !paste.card.follow_up() {
        match paste.result.recv_timeout(Duration::from_millis(50)) {
            Ok(result) => paste.end(result),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => paste.end(Err(LOST.into())),
        }
    }
    if !paste.running && !paste.card.failed() {
        return Ok(());
    }
    let options = eframe::NativeOptions {
        viewport: paste.card.window().with_icon(icon),
        centered: true,
        ..Default::default()
    };
    let window = wiz_ui::start::open(
        "CopyWiz",
        options,
        Box::new(|cc| {
            wiz_ui::configure_product(&cc.egui_ctx, Product::CopyWiz);
            Ok(Box::new(paste))
        }),
    );
    if window.is_ok() {
        return Ok(());
    }
    // There is no window, for example without a screen. The end of this program would also end the
    // copy, so let it finish.
    let result = worker.join().unwrap_or_else(|_| Err(LOST.into()));
    if let Err(why) = &result {
        rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Error)
            .set_title("CopyWiz")
            .set_description(why)
            .show();
    }
    result.map(drop)
}

/// What FileWiz asks for to find the clipboard. Windows does not need a window.
fn owner() -> isize {
    isize::from(cfg!(target_os = "linux") && std::env::var_os("DISPLAY").is_some())
}

#[cfg(not(target_os = "linux"))]
fn check_clipboard() -> Result<(), String> {
    Ok(())
}

/// FileWiz reads the clipboard of X11. GNOME and Cinnamon keep that up to date. Under Wayland,
/// other desktops only do so while a window of X11 is in front, and before that it can hold files
/// that were cut long ago.
#[cfg(target_os = "linux")]
fn check_clipboard() -> Result<(), String> {
    let desktops = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    let shared = (desktops.split(':')).any(|name| name == "GNOME" || name == "X-Cinnamon");
    if !wayland() || shared || x11_in_front().unwrap_or(false) {
        return Ok(());
    }
    Err("This desktop does not show CopyWiz the clipboard in a Wayland session. Nothing was pasted. Paste with the file manager itself, or log in to an X11 session.".into())
}

#[cfg(target_os = "linux")]
pub fn wayland() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some_and(|name| !name.is_empty())
}

/// Whether the window in front belongs to X11.
#[cfg(target_os = "linux")]
fn x11_in_front() -> Option<bool> {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{AtomEnum, ConnectionExt};
    let (connection, screen) = x11rb::connect(None).ok()?;
    let root = connection.setup().roots[screen].root;
    let name = connection.intern_atom(false, b"_NET_ACTIVE_WINDOW").ok()?;
    let name = name.reply().ok()?.atom;
    let window = connection.get_property(false, root, name, AtomEnum::WINDOW, 0, 1);
    let window = window.ok()?.reply().ok()?.value32()?.next()?;
    Some(window != x11rb::NONE)
}

impl eframe::App for Paste {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        if self.running {
            match self.result.try_recv() {
                Ok(result) => self.end(result),
                Err(TryRecvError::Disconnected) => self.end(Err(LOST.into())),
                Err(TryRecvError::Empty) => {}
            }
            ui.request_repaint_after(Duration::from_millis(100));
            if ui.input(|input| input.viewport().close_requested()) {
                ui.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            }
        }
        self.card.visible(ui.ctx());
        self.card.fill_window(ui);
        if !self.running && !self.card.failed() {
            ui.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

/// Explorer ends the path of a drive with a backslash, which hides the quote
/// after it.
pub fn folder(argument: &std::ffi::OsStr) -> PathBuf {
    match argument.to_str().and_then(|text| text.strip_suffix('"')) {
        Some(drive) if cfg!(windows) => PathBuf::from(format!("{drive}\\")),
        _ => PathBuf::from(argument),
    }
}
