//! The CopyWiz command line, shared by the `copywiz` and `cwz` executables.
//! Hand-rolled argument parsing keeps the binary small.

use copywiz_core::plan::Strategy;
use copywiz_core::{copy, medium, Options};
use std::ffi::OsString;
use std::path::PathBuf;
use std::process::{Command, ExitCode};

const HELP: &str = "\
CopyWiz - fast, honest file copy (copywiz, or cwz for short)

USAGE:
    copywiz copy [OPTIONS] <SRC> <DST>   copy a file, or a directory's contents, to DST
    copywiz media <PATH>...              show the storage type behind each path
    copywiz desktop                      open the CopyWiz desktop app
    copywiz --version | --help
    (cwz is the same program: cwz copy SRC DST or cwz desktop)

COPY OPTIONS:
    -j, --threads <N>             parallel copies (0 = automatic) [default: 0]
        --adaptive                tune the number of parallel copies while copying (experimental)
        --verify                  BLAKE3-verify every file (may read back from the cache)
        --no-clone                never try copy-on-write clones
        --no-times                do not copy timestamps
        --json                    print the full summary as JSON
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

pub fn main() -> ExitCode {
    match run(std::env::args_os().skip(1).collect()) {
        Ok(code) => code,
        Err(msg) => {
            eprintln!("copywiz: {msg}\n\n{HELP}");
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
            for p in it {
                let p = PathBuf::from(p);
                println!(
                    "{:?}\t{}",
                    medium::detect(&p),
                    printable(&p.display().to_string())
                );
            }
            Ok(ExitCode::SUCCESS)
        }
        Some("copy") => copy_cmd(it),
        Some("desktop") => desktop(it),
        _ => Err(format!("unknown command {cmd:?}")),
    }
}

/// File names can contain control characters; escape them so they can't drive the terminal.
fn printable(text: &str) -> String {
    text.chars()
        .flat_map(|c| {
            if c.is_control() {
                c.escape_default().collect()
            } else {
                vec![c]
            }
        })
        .collect()
}

fn desktop(args: impl Iterator<Item = OsString>) -> Result<ExitCode, String> {
    let executable = std::env::current_exe()
        .map_err(|error| format!("could not locate the running command: {error}"))?;
    let application =
        executable.with_file_name(format!("copywiz-desktop{}", std::env::consts::EXE_SUFFIX));
    let status = Command::new(&application)
        .args(args)
        .status()
        .map_err(|error| {
            format!(
                "could not open {}: {error}. The CopyWiz release package includes the desktop app.",
                application.display()
            )
        })?;
    Ok(if status.success() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

fn copy_cmd(mut it: impl Iterator<Item = OsString>) -> Result<ExitCode, String> {
    let mut o = Options::default();
    let mut json = false;
    let mut paths: Vec<PathBuf> = Vec::new();
    let num = |it: &mut dyn Iterator<Item = OsString>, flag: &str| -> Result<u64, String> {
        it.next()
            .and_then(|v| v.into_string().ok())
            .and_then(|v| v.parse().ok())
            .ok_or(format!("{flag} needs a number"))
    };
    while let Some(arg) = it.next() {
        match arg.to_str() {
            Some("-j" | "--threads") => o.threads = num(&mut it, "--threads")? as usize,
            Some("--verify") => o.verify = true,
            Some("--no-clone") => o.allow_clone = false,
            Some("--no-times") => o.preserve_times = false,
            Some("--json") => json = true,
            Some("--chunk-threshold-mib") => {
                o.chunk_threshold = num(&mut it, "--chunk-threshold-mib")?.saturating_mul(1 << 20)
            }
            Some("--chunk-mib") => o.chunk_size = num(&mut it, "--chunk-mib")?.max(1) << 20,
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
            Some("--retries") => o.retries = num(&mut it, "--retries")? as u32,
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

    let s = copy(&src, &dst, &o).map_err(|e| format!("{e}"))?;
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
            eprintln!(
                "error [{}] {}: {}",
                e.op,
                printable(&e.path),
                printable(&e.message)
            );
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

#[cfg(test)]
mod tests {
    #[test]
    fn control_characters_are_escaped() {
        assert_eq!(
            super::printable("a\u{1b}[2J\n\u{9b}é"),
            "a\\u{1b}[2J\\n\\u{9b}é"
        );
    }
}
