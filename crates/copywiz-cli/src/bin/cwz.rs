//! `cwz`: the short name of `copywiz` (Wiz family style: swz, fwz, cwz).
#[path = "../cli.rs"]
mod cli;

fn main() -> std::process::ExitCode {
    cli::main()
}
