#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(any(target_os = "linux", windows))]
mod paste;
#[cfg(any(target_os = "linux", windows))]
mod takeover;
mod transfer;

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{
    mpsc::{self, TryRecvError},
    Arc,
};
use std::time::Duration;

use copywiz_core::{Live, Options, Summary};
use eframe::egui::{self, Ui};
use transfer::{Outcome, Request};
use wiz_ui::metrics::SPACE;
use wiz_ui::transfer::{Action, Amount, Speed, State, Transfer};
use wiz_ui::{checkbox, Button, Header, Icon, Notice, Product};
#[cfg(any(target_os = "linux", windows))]
use wiz_ui::{settings::settings_card, switch};

const GUIDE: &str = "https://batchrouter.github.io/DocWiz/copywiz/";
const MARK: &[u8] = include_bytes!("../assets/copywiz-64.png");
#[cfg(any(target_os = "linux", windows))]
const USAGE: &str = "\
Usage: copywiz-desktop [OPTION]

  --paste FOLDER        copy or move the files on the clipboard into FOLDER
  --take-over on|off    let the file managers of this computer paste with CopyWiz
  --help, --version";
#[cfg(not(any(target_os = "linux", windows)))]
const USAGE: &str = "Usage: copywiz-desktop [--help | --version]";

fn main() -> Result<(), String> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    match args.as_slice() {
        [arg] if arg == "--version" || arg == "-V" => {
            let _ = writeln!(
                io::stdout().lock(),
                "copywiz-desktop {}",
                env!("CARGO_PKG_VERSION")
            );
            return Ok(());
        }
        [arg] if arg == "--help" || arg == "-h" => {
            let _ = writeln!(io::stdout().lock(), "{USAGE}");
            return Ok(());
        }
        #[cfg(any(target_os = "linux", windows))]
        [arg, folder] if arg == "--paste" => return paste::run(&paste::folder(folder), icon()?),
        #[cfg(any(target_os = "linux", windows))]
        [arg, on] if arg == "--take-over" && (on == "on" || on == "off") => {
            return takeover::set(on == "on")
        }
        [] => {}
        _ => return Err(USAGE.into()),
    }

    let options = eframe::NativeOptions {
        viewport: wiz_ui::frameless(egui::ViewportBuilder::default())
            .with_inner_size([780.0, 640.0])
            .with_min_inner_size([510.0, 420.0])
            .with_drag_and_drop(true)
            .with_icon(icon()?),
        ..Default::default()
    };
    wiz_ui::start::run(
        "CopyWiz",
        options,
        Box::new(|cc| {
            wiz_ui::configure_product(&cc.egui_ctx, Product::CopyWiz);
            Ok(Box::new(Desktop {
                details: true,
                #[cfg(any(target_os = "linux", windows))]
                takeover: (takeover::is_on(), None),
                ..Default::default()
            }))
        }),
    )
}

fn icon() -> Result<egui::IconData, String> {
    eframe::icon_data::from_png_bytes(MARK).map_err(|error| error.to_string())
}

fn title(ui: &mut Ui, text: &str) {
    ui.add_space(SPACE[2]);
    ui.label(egui::RichText::new(text).strong());
}

fn field(ui: &mut Ui, text: &mut String, hint: &str, label: &str) -> egui::Response {
    let edit = wiz_ui::text_edit(ui, text)
        .desired_width(f32::INFINITY)
        .hint_text(hint);
    let response = ui.add(edit);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::TextEdit, true, label));
    response
}

#[derive(Default)]
struct PathField {
    display: String,
    selected: Option<PathBuf>,
}

impl PathField {
    fn set(&mut self, path: PathBuf) {
        self.display = path.to_string_lossy().into_owned();
        self.selected = Some(path);
    }

    fn path(&self) -> PathBuf {
        self.selected
            .clone()
            .unwrap_or_else(|| PathBuf::from(&self.display))
    }

    /// The path, with the buttons that fill it in behind it.
    fn edit(&mut self, ui: &mut Ui, label: &str, buttons: impl FnOnce(&mut Ui) -> Option<PathBuf>) {
        let row = egui::vec2(ui.available_width(), wiz_ui::CONTROL_HEIGHT);
        let layout = egui::Layout::right_to_left(egui::Align::Center);
        ui.allocate_ui_with_layout(row, layout, |ui| {
            if let Some(path) = buttons(ui) {
                self.set(path);
            }
            if field(ui, &mut self.display, label, label).changed() {
                self.selected = None;
            }
        });
    }
}

struct Job {
    live: Arc<Live>,
    speed: Speed,
    places: String,
    result: mpsc::Receiver<Result<Outcome, String>>,
}

#[derive(Default)]
struct Desktop {
    source: PathField,
    directory: PathField,
    name: String,
    options: Options,
    job: Option<Job>,
    outcome: Option<Result<Outcome, String>>,
    notice: Option<&'static str>,
    details: bool,
    /// Whether other file managers paste with CopyWiz, and why that could not be changed.
    #[cfg(any(target_os = "linux", windows))]
    takeover: (bool, Option<String>),
}

impl Desktop {
    fn start(&mut self, ctx: &egui::Context) {
        let live = Arc::new(Live::default());
        let (sender, result) = mpsc::channel();
        let request = Request {
            source: self.source.path(),
            directory: self.directory.path(),
            name: self.name.clone(),
            options: Options {
                live: Some(live.clone()),
                ..self.options.clone()
            },
        };
        let name = |path: &Path| {
            let name = path.file_name().unwrap_or(path.as_os_str());
            name.to_string_lossy().into_owned()
        };
        let places = format!(
            "From {} to {}",
            name(&request.source),
            name(&request.directory)
        );
        let ctx = ctx.clone();
        self.outcome = None;
        self.notice = None;
        match std::thread::Builder::new()
            .name("copywiz-transfer".into())
            .spawn(move || {
                let _ = sender.send(transfer::execute(&request));
                ctx.request_repaint();
            }) {
            Ok(_) => {
                self.job = Some(Job {
                    live,
                    speed: Speed::default(),
                    places,
                    result,
                })
            }
            Err(error) => self.outcome = Some(Err(format!("Could not start copying: {error}"))),
        }
    }

    fn poll(&mut self, ctx: &egui::Context) {
        let Some(job) = &self.job else { return };
        match job.result.try_recv() {
            Ok(outcome) => self.outcome = Some(outcome),
            Err(TryRecvError::Disconnected) => {
                self.outcome = Some(Err("The copy worker stopped unexpectedly.".into()))
            }
            Err(TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(100));
                return;
            }
        }
        self.job = None;
        self.notice = None;
    }

    fn form(&mut self, ui: &mut Ui) {
        title(ui, "Copy");
        self.source.edit(ui, "File or folder", |ui| {
            let folder = Button::secondary(Icon::Folder, "Choose folder");
            let file = Button::secondary(Icon::File, "Choose file");
            if ui.add(folder).clicked() {
                rfd::FileDialog::new().pick_folder()
            } else if ui.add(file).clicked() {
                rfd::FileDialog::new().pick_file()
            } else {
                None
            }
        });
        title(ui, "Into");
        self.directory.edit(ui, "Existing folder", |ui| {
            let folder = Button::secondary(Icon::Folder, "Choose folder");
            (ui.add(folder).clicked())
                .then(|| rfd::FileDialog::new().pick_folder())
                .flatten()
        });
        title(ui, "Name of the copy");
        let original = self.source.path();
        let name = original.file_name().unwrap_or_default().to_string_lossy();
        let hint = if name.is_empty() {
            "The same name"
        } else {
            &name
        };
        field(ui, &mut self.name, hint, "Name of the copy");
        ui.weak("Files and folders that are already there stay as they are.");
        ui.add_space(SPACE[2]);
        ui.collapsing("Copy options", |ui| {
            let options = &mut self.options;
            checkbox(
                ui,
                &mut options.verify,
                "Check every copied byte with BLAKE3",
            );
            if options.verify {
                ui.weak("The check may read the copy from memory rather than from the drive.");
            }
            checkbox(ui, &mut options.preserve_times, "Keep timestamps");
            checkbox(ui, &mut options.preserve_permissions, "Keep permissions");
            #[cfg(unix)]
            checkbox(
                ui,
                &mut options.preserve_owner,
                "Keep owner and group when permitted",
            );
            checkbox(ui, &mut options.allow_clone, "Allow copy-on-write cloning");
            ui.horizontal(|ui| {
                ui.label("Workers");
                ui.add(egui::DragValue::new(&mut options.threads).range(0..=128));
                ui.weak("0 uses automatic selection");
            });
        });
    }

    fn action(&mut self, ui: &mut Ui) {
        let Some(job) = &mut self.job else {
            let ready = !self.source.display.is_empty() && !self.directory.display.is_empty();
            if ui
                .add_enabled(ready, Button::primary(Icon::Copy, "Copy"))
                .clicked()
            {
                self.start(ui.ctx());
            }
            return;
        };
        let amount = Amount {
            files: job.live.files(),
            bytes: job.live.bytes(),
        };
        let state = if job.live.is_stopped() {
            State::Stopping
        } else if job.live.is_paused() {
            State::Paused
        } else if amount.files.1 == 0 {
            State::Looking
        } else {
            State::Running
        };
        let now = ui.input(|input| input.time);
        job.speed.record(now, amount, state != State::Running);
        let current = job.live.current();
        let transfer = Transfer {
            title: &format!("Copying {}", wiz_ui::transfer::files(amount.files.1)),
            places: &job.places,
            current: &current.to_string_lossy(),
            amount,
            speed: &job.speed,
            state,
            can_pause: true,
        };
        match transfer.show(ui, &mut self.details) {
            Some(Action::Pause) => job.live.pause(),
            Some(Action::Resume) => job.live.resume(),
            Some(Action::Stop) => job.live.stop(),
            Some(Action::Close) | None => {}
        }
    }

    #[cfg(any(target_os = "linux", windows))]
    fn file_managers(&mut self, ui: &mut Ui) {
        let (on, problem) = &mut self.takeover;
        settings_card(ui, "Your file manager", Some(takeover::about()), |ui| {
            if switch(ui, on, "Paste with CopyWiz").changed() {
                *problem = takeover::set(*on).err();
                *on = takeover::is_on();
            }
            if let Some(problem) = problem {
                let _ = Notice::error(problem).show(ui);
            }
        });
    }
}

impl eframe::App for Desktop {
    fn ui(&mut self, root: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = root.ctx().clone();
        self.poll(&ctx);
        if self.job.is_some() && ctx.input(|input| input.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.notice = Some("The copy is running. Stop it or let it finish before closing.");
        }
        if self.job.is_none() {
            let dropped = ctx.input(|input| input.raw.dropped_files.clone());
            match dropped.as_slice() {
                [file] => {
                    if let Some(path) = &file.path {
                        self.source.set(path.clone());
                        self.notice = None;
                    }
                }
                [_, _, ..] => self.notice = Some("Drop one file or folder at a time."),
                [] => {}
            }
        }
        Header::new(Product::CopyWiz)
            .window()
            .show_inside(root, |bar| {
                bar.trailing(|ui| {
                    if ui.add(Button::quiet(Icon::Document, "DocWiz")).clicked() {
                        ctx.open_url(egui::OpenUrl::new_tab(GUIDE));
                    }
                });
            });
        let frame = egui::Frame::new()
            .fill(wiz_ui::palette(&ctx).panel)
            .inner_margin(egui::Margin {
                right: 0,
                ..egui::Margin::same(24)
            });
        egui::CentralPanel::default()
            .frame(frame)
            .show_inside(root, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    // The scroll bar has the edge of the window.
                    ui.set_width(ui.available_width() - SPACE[5]);
                    if self.job.is_none() {
                        self.form(ui);
                        ui.add_space(SPACE[3]);
                    }
                    self.action(ui);
                    if let Some(notice) = self.notice {
                        let _ = Notice::warning(notice).show(ui);
                    }
                    if let Some(outcome) = &self.outcome {
                        ui.separator();
                        show_result(ui, outcome);
                    }
                    #[cfg(any(target_os = "linux", windows))]
                    if self.job.is_none() {
                        ui.add_space(SPACE[5]);
                        self.file_managers(ui);
                    }
                });
            });
    }
}

fn show_result(ui: &mut Ui, outcome: &Result<Outcome, String>) {
    match outcome {
        Ok(Outcome::Copied {
            destination,
            summary,
        }) => {
            ui.heading(if summary.dropped.is_empty() {
                "Copy complete"
            } else {
                "Copy complete with warnings"
            });
            ui.label(display_path(destination));
            show_summary(ui, summary);
        }
        Ok(Outcome::Incomplete(summary)) => {
            ui.heading("Copy failed");
            ui.label("The staged copy was discarded.");
            show_summary(ui, summary);
        }
        Ok(Outcome::Cancelled) => {
            let _ = Notice::info("Copy cancelled. The staged copy was discarded.").show(ui);
        }
        Err(message) => {
            let _ = Notice::error(message).show(ui);
        }
    }
}

fn show_summary(ui: &mut Ui, summary: &Summary) {
    ui.label(format!(
        "{} copied · {} · {} verified · {:.2} s",
        wiz_ui::transfer::files(summary.files_copied),
        wiz_ui::transfer::size(summary.bytes_copied),
        summary.verified_files,
        summary.elapsed_secs
    ));
    if summary.dirs_created + summary.symlinks_created + summary.hardlinks_created > 0 {
        ui.label(format!(
            "{} folders · {} symbolic links · {} hard links",
            summary.dirs_created, summary.symlinks_created, summary.hardlinks_created
        ));
    }
    if summary.verify_mismatches > 0 {
        ui.label(format!(
            "{} verification mismatches",
            summary.verify_mismatches
        ));
    }
    for (name, count) in &summary.dropped {
        ui.label(format!("{}: {count}", name.replace('_', " ")));
    }
    if summary.errors_total > 0 {
        ui.collapsing(format!("Errors ({})", summary.errors_total), |ui| {
            if summary.errors_total > summary.errors.len() as u64 {
                ui.label(format!(
                    "Showing the first {} errors.",
                    summary.errors.len()
                ));
            }
            for error in &summary.errors {
                ui.label(format!("{} · {}: {}", error.op, error.path, error.message));
            }
        });
    }
    if !summary.limitations.is_empty() {
        ui.collapsing("Copy limitations", |ui| {
            for limitation in &summary.limitations {
                ui.label(limitation);
            }
        });
    }
}

fn display_path(path: &Path) -> String {
    let text = path.to_string_lossy();
    if cfg!(windows) {
        if let Some(share) = text.strip_prefix(r"\\?\UNC\") {
            return format!(r"\\{share}");
        }
        if let Some(local) = text.strip_prefix(r"\\?\") {
            return local.to_owned();
        }
    }
    text.into_owned()
}
