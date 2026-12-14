//! The CopyWiz command line, shared by the `copywiz` and `cwz` executables.
//! Hand-rolled argument parsing keeps the binary small.

use copywiz_core::plan::Strategy;
use copywiz_core::{copy, medium, sync, Options};
use std::ffi::OsString;
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const HELP: &str = "\
CopyWiz - fast, honest file copy (copywiz, or cwz for short)

USAGE:
    copywiz copy [OPTIONS] <SRC> <DST>   copy a file, or a directory's contents, to DST
    copywiz sync [OPTIONS] <SRC> <DST>   sync new and changed files from one directory into another
    copywiz media <PATH>...              show the storage type behind each path
    copywiz --version | --help
    (cwz is the same program: cwz copy SRC DST)

Run copywiz sync --help or copywiz media --help for command details.
Use -- before paths that start with a hyphen.

COPY OPTIONS:
    -j, --threads <N>             parallel copies (0 = automatic) [default: 0]
        --adaptive                tune the number of parallel copies while copying (experimental)
        --verify                  BLAKE3-verify every file after copying
        --no-clone                never try copy-on-write clones
        --no-times                do not copy timestamps
        --json                    print the full summary as JSON
        --progress                report periodic copy progress on standard error
        --chunk-threshold-mib <N> files >= N MiB may be copied in parallel chunks [default: 64]
        --chunk-mib <N>           chunk size for parallel copy [default: 16]
        --strategy <S>            force clone|os_copy|buffered|chunked (experiments)
        --order <O>               size|walk|big-then-walk|disk file order [default: big-then-walk]
        --deferred-close <N>      close written files on N background threads [default: 0]
        --pipeline                start copying while still scanning (walk order)
        --copyfile2 | --copyfileex  Windows copy API for OS copies
        --retries <N>             retries per file for transient errors [default: 3]
        --queue | --no-queue      one shared in-order work queue vs split ranges
        --copy-flags <N|0xN>      Windows: extra COPY_FILE_* flags (experiments)
        --src-flags <N|0xN>       Windows: extra CreateFile flags for sources CopyWiz opens (experiments)
        --unbuffered-mib <N>      Windows: OS copies of files >= N MiB bypass the cache [default: 8192]
";

const SYNC_HELP: &str = "\
Usage: copywiz sync [--dry-run] [--verify] [--json] <SRC> <DST>

Sync new and changed files between directories. Destination-only files are retained.
Files with the same size and modification time are unchanged by default.
Source links and special files are skipped. Existing destination links and type conflicts are errors.

    --dry-run   Plan changes without writing files or creating directories
    --verify    Compare equal-sized files by BLAKE3 and verify copies before publishing
    --json      Print one JSON summary on standard output

Use -- before paths that start with a hyphen.
";

pub fn main() -> ExitCode {
    match run(std::env::args_os().skip(1).collect()) {
        Ok(code) => code,
        Err(msg) => {
            eprintln!("copywiz: {msg}\nSee copywiz --help.");
            ExitCode::from(2)
        }
    }
}

fn run(args: Vec<OsString>) -> Result<ExitCode, String> {
    let mut it = args.into_iter();
    let cmd = it.next().ok_or("missing command")?;
    match cmd.to_str() {
        Some("-h" | "--help" | "help") => {
            print!("{HELP}");
            Ok(ExitCode::SUCCESS)
        }
        Some("-V" | "--version") => {
            println!("copywiz {}", env!("CARGO_PKG_VERSION"));
            Ok(ExitCode::SUCCESS)
        }
        Some("media") => {
            let mut paths = Vec::new();
            let mut literal = false;
            for arg in it {
                match (literal, arg.to_str()) {
                    (false, Some("--")) => literal = true,
                    (false, Some("-h" | "--help")) => {
                        println!("Usage: copywiz media <PATH>...\nShow the storage type behind each path. Use -- before paths that start with a hyphen.");
                        return Ok(ExitCode::SUCCESS);
                    }
                    _ => paths.push(PathBuf::from(arg)),
                }
            }
            if paths.is_empty() {
                return Err("media needs at least one path".into());
            }
            for p in paths {
                println!("{:?}\t{}", medium::detect(&p), p.display());
            }
            Ok(ExitCode::SUCCESS)
        }
        Some("copy") => copy_cmd(it),
        Some("sync") => sync_cmd(it),
        _ => Err(format!("unknown command {cmd:?}")),
    }
}

fn copy_cmd(mut it: impl Iterator<Item = OsString>) -> Result<ExitCode, String> {
    let mut o = Options::default();
    let mut json = false;
    let mut progress = false;
    let mut paths: Vec<PathBuf> = Vec::new();
    let num = |it: &mut dyn Iterator<Item = OsString>, flag: &str| -> Result<u64, String> {
        it.next()
            .and_then(|v| v.into_string().ok())
            .and_then(|v| v.parse().ok())
            .ok_or(format!("{flag} needs a number"))
    };
    while let Some(arg) = it.next() {
        match arg.to_str() {
            Some("-h" | "--help") => {
                print!("{HELP}");
                return Ok(ExitCode::SUCCESS);
            }
            Some("--") => {
                paths.extend(it.map(PathBuf::from));
                break;
            }
            Some("-j" | "--threads") => o.threads = num(&mut it, "--threads")? as usize,
            Some("--verify") => o.verify = true,
            Some("--no-clone") => o.allow_clone = false,
            Some("--no-times") => o.preserve_times = false,
            Some("--json") => json = true,
            Some("--progress") => progress = true,
            Some("--chunk-threshold-mib") => {
                o.chunk_threshold = num(&mut it, "--chunk-threshold-mib")?.saturating_mul(1 << 20)
            }
            Some("--chunk-mib") => {
                o.chunk_size = num(&mut it, "--chunk-mib")?
                    .max(1)
                    .checked_mul(1 << 20)
                    .ok_or("--chunk-mib is too large")?;
            }
            Some("--unbuffered-mib") => {
                o.unbuffered_threshold = num(&mut it, "--unbuffered-mib")?.saturating_mul(1 << 20)
            }
            Some("--pipeline") => o.pipeline = true,
            Some("--copyfile2") => o.copyfile2 = true,
            Some(f @ ("--copy-flags" | "--src-flags")) => {
                let v = it
                    .next()
                    .and_then(|v| v.into_string().ok())
                    .unwrap_or_default();
                let parsed = match v.strip_prefix("0x") {
                    Some(h) => u32::from_str_radix(h, 16).ok(),
                    None => v.parse().ok(),
                };
                let n = parsed.ok_or(format!("bad {f} {v:?}"))?;
                if f == "--copy-flags" {
                    o.win_copy_flags = n
                } else {
                    o.win_src_flags = n
                }
            }
            Some("--retries") => {
                o.retries = u32::try_from(num(&mut it, "--retries")?)
                    .map_err(|_| "--retries is too large")?;
            }
            Some("--adaptive") => o.adaptive = true,
            Some("--fixed") => o.adaptive = false,
            Some("--queue") => o.queue = true,
            Some("--no-queue") => o.queue = false,
            Some("--copyfileex") => o.copyfile2 = false,
            Some("--deferred-close") => {
                o.deferred_close = num(&mut it, "--deferred-close")? as usize
            }
            Some("--order") => {
                let s = it
                    .next()
                    .and_then(|v| v.into_string().ok())
                    .unwrap_or_default();
                o.order = copywiz_core::Order::parse(&s).ok_or(format!("unknown order {s:?}"))?;
            }
            Some("--strategy") => {
                let s = it
                    .next()
                    .and_then(|v| v.into_string().ok())
                    .unwrap_or_default();
                o.force_strategy =
                    Some(Strategy::parse(&s).ok_or(format!("unknown strategy {s:?}"))?);
            }
            Some(s) if s.starts_with('-') && s.len() > 1 => {
                return Err(format!("unknown option {s}"))
            }
            _ => paths.push(PathBuf::from(arg)),
        }
    }
    let [src, dst] = <[PathBuf; 2]>::try_from(paths)
        .map_err(|_| "copy needs exactly <SRC> <DST>".to_string())?;

    if progress {
        let last = Mutex::new(None::<Instant>);
        o.progress = Some(Arc::new(move |sample| {
            let mut last = last.lock().unwrap();
            if !matches!(*last, Some(line) if line.elapsed() < Duration::from_secs(1)) {
                let _ = writeln!(
                    io::stderr().lock(),
                    "CopyWiz: {} files processed, {} bytes copied",
                    sample.files_done,
                    sample.bytes_done
                );
                *last = Some(Instant::now());
            }
        }));
    }
    let s = match copy(&src, &dst, &o) {
        Ok(summary) => summary,
        Err(error) => {
            eprintln!("copywiz: could not copy {src:?} to {dst:?}: {error}");
            return Ok(ExitCode::FAILURE);
        }
    };
    if json {
        println!("{}", s.to_json());
    } else {
        println!(
            "{} files, {:.1} MB in {:.2}s ({:.0} MB/s, {} threads, {:?} -> {:?})",
            s.files_copied,
            s.bytes_copied as f64 / 1e6,
            s.elapsed_secs,
            s.throughput_mb_s,
            s.threads,
            s.src_medium.unwrap_or(medium::Medium::Unknown),
            s.dst_medium.unwrap_or(medium::Medium::Unknown),
        );
        if let Some(first) = s.governor.first() {
            println!(
                "self-tuning: {} -> {} parallel copies over {} steps",
                first.1,
                s.threads,
                s.governor.len()
            );
        }
        let phases: Vec<_> = s
            .phases
            .iter()
            .map(|(k, v)| format!("{k} {v:.2}s"))
            .collect();
        println!("phases: {}", phases.join(", "));
        let strategies: Vec<_> = s
            .strategies
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect();
        println!("strategies: {}", strategies.join(" "));
        if s.retries > 0 {
            println!("retries: {}", s.retries);
        }
        if o.verify {
            println!(
                "verified: {} files, {} mismatches",
                s.verified_files, s.verify_mismatches
            );
        }
        for (k, v) in &s.dropped {
            println!("NOT preserved: {k} x{v}");
        }
        for e in s.errors.iter().take(20) {
            eprintln!("error [{}] {}: {}", e.op, e.path, e.message);
        }
        if s.errors_total > 20 {
            eprintln!("... {} more errors (use --json)", s.errors_total - 20);
        }
    }
    Ok(if s.ok() {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    })
}

fn sync_cmd(mut args: impl Iterator<Item = OsString>) -> Result<ExitCode, String> {
    let mut dry_run = false;
    let mut verify = false;
    let mut json = false;
    let mut paths = Vec::new();
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("-h" | "--help") => {
                print!("{SYNC_HELP}");
                return Ok(ExitCode::SUCCESS);
            }
            Some("--") => {
                paths.extend(args.map(PathBuf::from));
                break;
            }
            Some("--dry-run") => dry_run = true,
            Some("--verify") => verify = true,
            Some("--json") => json = true,
            Some(flag) if flag.starts_with('-') && flag.len() > 1 => {
                return Err(format!("unknown sync option {flag}"));
            }
            _ => paths.push(PathBuf::from(arg)),
        }
    }
    let [src, dst] = <[PathBuf; 2]>::try_from(paths)
        .map_err(|_| "sync needs exactly <SRC> <DST>".to_string())?;
    let summary = sync(&src, &dst, dry_run, verify);
    if json {
        println!("{}", summary.to_json());
    } else {
        if summary.plan_complete {
            if dry_run {
                println!(
                    "Would copy {} files ({} updates) and create {} directories",
                    summary.files_to_copy, summary.files_to_update, summary.dirs_to_create
                );
                for change in &summary.changes {
                    println!("  {} {:?}", change.action, change.path);
                }
                if summary.changes_truncated {
                    println!(
                        "  ... {} more changes",
                        summary.files_to_copy - summary.changes.len() as u64
                    );
                }
            } else {
                println!(
                    "Copied {} of {} planned files and created {} of {} planned directories",
                    summary.files_copied,
                    summary.files_to_copy,
                    summary.dirs_created,
                    summary.dirs_to_create
                );
            }
            println!(
                "Unchanged: {} files. Skipped: {} entries.",
                summary.files_unchanged, summary.skipped
            );
            if verify && !dry_run {
                println!(
                    "Verified {} staged files, {} mismatches",
                    summary.verified_files, summary.verify_mismatches
                );
            }
        }
        for error in &summary.errors {
            eprintln!(
                "copywiz: [{}] {:?}: {}",
                error.op, error.path, error.message
            );
        }
    }
    Ok(if summary.ok() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}
