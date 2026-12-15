#![cfg_attr(windows, windows_subsystem = "windows")]

mod transfer;

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc::{self, TryRecvError},
    Arc, Mutex,
};
use std::time::Duration;

use copywiz_core::{Options, Progress, Summary};
use eframe::egui::{self, Ui};
use transfer::{Outcome, Request};
use wiz_ui::{Button, Header, Icon, Product};

const GUIDE: &str = "https://batchrouter.github.io/DocWiz/copywiz/";
const MARK: &[u8] = include_bytes!("../assets/copywiz-64.png");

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
            let _ = writeln!(
                io::stdout().lock(),
                "Usage: copywiz-desktop [--help | --version]"
            );
            return Ok(());
        }
        [] => {}
        _ => return Err("Usage: copywiz-desktop [--help | --version]".into()),
    }

    let icon = eframe::icon_data::from_png_bytes(MARK).map_err(|error| error.to_string())?;
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([780.0, 658.0])
            .with_min_inner_size([510.0, 420.0])
            .with_drag_and_drop(true)
            .with_icon(icon),
        ..Default::default()
    };
    eframe::run_native(
        "CopyWiz",
        options,
        Box::new(|cc| {
            wiz_ui::configure_product(&cc.egui_ctx, Product::CopyWiz);
            Ok(Box::new(Desktop::default()))
        }),
    )
    .map_err(|error| error.to_string())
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

    fn edit(&mut self, ui: &mut Ui, label: &str) {
        let response = ui.add(
            egui::TextEdit::singleline(&mut self.display)
                .desired_width(f32::INFINITY)
                .hint_text(label),
        );
        response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::TextEdit, true, label));
        if response.changed() {
            self.selected = None;
        }
    }
}

struct Job {
    cancel: Arc<AtomicBool>,
    progress: Arc<Mutex<Option<Progress>>>,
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
}

impl Desktop {
    fn start(&mut self, ctx: &egui::Context) {
        let cancel = Arc::new(AtomicBool::new(false));
        let progress = Arc::new(Mutex::new(None));
        let (sender, result) = mpsc::channel();
        let request = Request {
            source: self.source.path(),
            directory: self.directory.path(),
            name: self.name.clone(),
            options: Options {
                cancel: Some(cancel.clone()),
                progress: Some(Arc::new({
                    let progress = progress.clone();
                    move |snapshot: Progress| {
                        let mut latest = progress.lock().unwrap();
                        // Callbacks from parallel copies can arrive out of order.
                        if latest.is_none_or(|old: Progress| snapshot.files_done >= old.files_done)
                        {
                            *latest = Some(snapshot);
                        }
                    }
                })),
                ..self.options.clone()
            },
        };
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
                    cancel,
                    progress,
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
                ctx.request_repaint_after(Duration::from_millis(150));
                return;
            }
        }
        self.job = None;
        self.notice = None;
    }

    fn form(&mut self, ui: &mut Ui) {
        ui.label(egui::RichText::new("Source").strong());
        self.source.edit(ui, "File or folder to copy");
        ui.horizontal(|ui| {
            if ui
                .add(Button::secondary(Icon::File, "Choose file"))
                .clicked()
            {
                if let Some(path) = rfd::FileDialog::new().pick_file() {
                    self.source.set(path);
                }
            }
            if ui
                .add(Button::secondary(Icon::Folder, "Choose folder"))
                .clicked()
            {
                if let Some(path) = rfd::FileDialog::new().pick_folder() {
                    self.source.set(path);
                }
            }
        });
        ui.add_space(12.0);
        ui.label(egui::RichText::new("Destination folder").strong());
        self.directory
            .edit(ui, "Existing folder to receive the copy");
        if ui
            .add(Button::secondary(Icon::Folder, "Choose destination"))
            .clicked()
        {
            if let Some(path) = rfd::FileDialog::new().pick_folder() {
                self.directory.set(path);
            }
        }
        ui.add_space(12.0);
        ui.label(egui::RichText::new("Name of the copy").strong());
        let original = self.source.path();
        let name = original.file_name().unwrap_or_default().to_string_lossy();
        ui.add(
            egui::TextEdit::singleline(&mut self.name)
                .desired_width(f32::INFINITY)
                .hint_text(if name.is_empty() {
                    "Use original name"
                } else {
                    &name
                }),
        )
        .widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::TextEdit, true, "Name of the copy")
        });
        ui.weak("CopyWiz uses a new name at the destination and leaves existing files and folders intact.");
        ui.add_space(12.0);
        ui.collapsing("Copy options", |ui| {
            ui.checkbox(&mut self.options.verify, "Verify copied bytes with BLAKE3");
            ui.checkbox(&mut self.options.preserve_times, "Keep timestamps");
            ui.checkbox(&mut self.options.preserve_permissions, "Keep permissions");
            #[cfg(unix)]
            ui.checkbox(
                &mut self.options.preserve_owner,
                "Keep owner and group when permitted",
            );
            ui.checkbox(&mut self.options.allow_clone, "Allow copy-on-write cloning");
            ui.horizontal(|ui| {
                ui.label("Workers");
                ui.add(egui::DragValue::new(&mut self.options.threads).range(0..=128));
                ui.weak("0 uses automatic selection");
            });
        });
    }

    fn action(&mut self, ui: &mut Ui) {
        let Some(job) = &self.job else {
            let ready = !self.source.display.is_empty() && !self.directory.display.is_empty();
            if ui
                .add_enabled(ready, Button::primary(Icon::Copy, "Copy"))
                .clicked()
            {
                self.start(ui.ctx());
            }
            return;
        };
        let cancelling = job.cancel.load(Ordering::Relaxed);
        if ui
            .add_enabled(!cancelling, Button::secondary(Icon::Stop, "Cancel copy"))
            .clicked()
        {
            job.cancel.store(true, Ordering::Relaxed);
        }
        if cancelling {
            ui.label("Cancelling. Waiting for in-progress file operations to finish.");
        } else if let Some(progress) = *job.progress.lock().unwrap() {
            let fraction = progress.files_done as f32 / progress.files_total.max(1) as f32;
            ui.add(
                egui::ProgressBar::new(fraction.clamp(0.0, 1.0)).text(format!(
                    "{} / {} files   ·   {} / {}",
                    progress.files_done,
                    progress.files_total,
                    bytes(progress.bytes_done),
                    bytes(progress.bytes_total)
                )),
            );
        } else {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Preparing the copy…");
            });
        }
    }
}

impl eframe::App for Desktop {
    fn ui(&mut self, root: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = root.ctx().clone();
        self.poll(&ctx);
        if self.job.is_some() && ctx.input(|input| input.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.notice = Some("The copy is running. Cancel it or let it finish before closing.");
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
        Header::new(Product::CopyWiz).show_inside(root, |bar| {
            bar.trailing(|ui| {
                if ui.add(Button::quiet(Icon::Document, "DocWiz")).clicked() {
                    ctx.open_url(egui::OpenUrl::new_tab(GUIDE));
                }
            });
        });
        egui::CentralPanel::default().show_inside(root, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.heading("Copy files and folders");
                ui.add_space(12.0);
                ui.add_enabled_ui(self.job.is_none(), |ui| self.form(ui));
                ui.add_space(16.0);
                self.action(ui);
                if let Some(notice) = self.notice {
                    ui.label(notice);
                }
                if let Some(outcome) = &self.outcome {
                    ui.separator();
                    show_result(ui, outcome);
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
            ui.label("Copy cancelled. The staged copy was discarded.");
        }
        Err(message) => {
            ui.label(message);
        }
    }
}

fn show_summary(ui: &mut Ui, summary: &Summary) {
    ui.label(format!(
        "{} files copied · {} · {} verified · {:.2} s",
        summary.files_copied,
        bytes(summary.bytes_copied),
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

fn bytes(count: u64) -> String {
    if count < 1024 {
        return format!("{count} B");
    }
    let mut value = count as f64;
    for unit in ["KiB", "MiB", "GiB", "TiB", "PiB", "EiB"] {
        value /= 1024.0;
        if value < 1024.0 {
            return format!("{value:.1} {unit}");
        }
    }
    unreachable!("a byte count fits within 16 EiB")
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
