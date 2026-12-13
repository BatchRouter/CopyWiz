<h1 align="center"><img src="site/assets/copywiz.svg" width="48" height="48" alt=""><br>CopyWiz</h1>
<p align="center">Copy files and folders on Windows, macOS and Linux. Verify file contents on request and see which metadata the copy preserved.</p>
<p align="center">
  <a href="#install"><strong>Install CopyWiz</strong></a>
  · <a href="https://batchrouter.github.io/CopyWiz/">Website</a>
  · <a href="#the-race">Benchmarks</a>
  · <a href="#embed-it">Use it from your own code</a>
  · <a href="https://batchrouter.github.io/StartWiz/">StartWiz</a>
</p>

## Install

**Windows x64 and arm64**, from PowerShell 5.1 or later.

```powershell
irm https://batchrouter.github.io/CopyWiz/install.ps1 | iex
```

If you already use [Scoop](https://scoop.sh/), install the Windows x64 or arm64 release from the StartWiz catalog.

```powershell
scoop install https://raw.githubusercontent.com/BatchRouter/StartWiz/main/bucket/copywiz.json
```

**macOS 11 or later**, on Apple Silicon or Intel, from Terminal with `curl` and `sh`.

```sh
curl -fsSL https://batchrouter.github.io/CopyWiz/install.sh | sh
```

**Linux x64 and arm64**, from a shell with `curl`, `tar`, `install` and either `sha256sum` or `shasum`.

```sh
curl -fsSL https://batchrouter.github.io/CopyWiz/install.sh | sh
```

These commands install the current public release and verify the downloaded package's [SHA-256 checksum](https://github.com/BatchRouter/CopyWiz/releases/latest/download/SHA256SUMS). Windows installs both commands and the C SDK in `%LOCALAPPDATA%\Programs\CopyWiz` and updates your user PATH. Open a new PowerShell window and run `cwz --version`. The macOS and Linux script installs both commands in `~/.local/bin`. If needed, add that directory to PATH with `export PATH="$HOME/.local/bin:$PATH"`.

Native packages and portable archives also include the C library and header. The macOS and Linux shell installer installs the commands and licenses.

| System | Native packages | Portable archive |
| --- | --- | --- |
| Windows x64 | [Setup](https://github.com/BatchRouter/CopyWiz/releases/latest/download/copywiz-windows-x64-setup.exe) | [ZIP](https://github.com/BatchRouter/CopyWiz/releases/latest/download/copywiz-windows-x64.zip) |
| Windows arm64 | [Setup](https://github.com/BatchRouter/CopyWiz/releases/latest/download/copywiz-windows-arm64-setup.exe) | [ZIP](https://github.com/BatchRouter/CopyWiz/releases/latest/download/copywiz-windows-arm64.zip) |
| macOS Universal (Apple Silicon and Intel) | [DMG](https://github.com/BatchRouter/CopyWiz/releases/latest/download/copywiz-macos-universal.dmg) · [PKG](https://github.com/BatchRouter/CopyWiz/releases/latest/download/copywiz-macos-universal.pkg) | [TAR.GZ](https://github.com/BatchRouter/CopyWiz/releases/latest/download/copywiz-macos-universal.tar.gz) |
| macOS Apple Silicon | [DMG](https://github.com/BatchRouter/CopyWiz/releases/latest/download/copywiz-macos-apple-silicon.dmg) · [PKG](https://github.com/BatchRouter/CopyWiz/releases/latest/download/copywiz-macos-apple-silicon.pkg) | [TAR.GZ](https://github.com/BatchRouter/CopyWiz/releases/latest/download/copywiz-macos-apple-silicon.tar.gz) |
| macOS Intel | [DMG](https://github.com/BatchRouter/CopyWiz/releases/latest/download/copywiz-macos-intel.dmg) · [PKG](https://github.com/BatchRouter/CopyWiz/releases/latest/download/copywiz-macos-intel.pkg) | [TAR.GZ](https://github.com/BatchRouter/CopyWiz/releases/latest/download/copywiz-macos-intel.tar.gz) |
| Linux x64 | [DEB](https://github.com/BatchRouter/CopyWiz/releases/latest/download/copywiz-linux-x64.deb) · [RPM](https://github.com/BatchRouter/CopyWiz/releases/latest/download/copywiz-linux-x64.rpm) | [TAR.GZ](https://github.com/BatchRouter/CopyWiz/releases/latest/download/copywiz-linux-x64.tar.gz) |
| Linux arm64 | [DEB](https://github.com/BatchRouter/CopyWiz/releases/latest/download/copywiz-linux-arm64.deb) · [RPM](https://github.com/BatchRouter/CopyWiz/releases/latest/download/copywiz-linux-arm64.rpm) | [TAR.GZ](https://github.com/BatchRouter/CopyWiz/releases/latest/download/copywiz-linux-arm64.tar.gz) |

- Windows Setup installs for the current user, updates PATH and registers an uninstaller.
- On macOS, open the disk image and launch `CopyWiz.pkg`, or download the PKG directly. The package installs in `/usr/local` and may request an administrator password. The installer package is unsigned and the binaries are ad-hoc signed.
- On Debian or Ubuntu, install the downloaded package with `sudo apt install ./copywiz-linux-x64.deb`. On Fedora, run `sudo dnf install ./copywiz-linux-x64.rpm`. Substitute the arm64 file name on an arm64 system.
- To pin Windows to v0.3.0, use `& ([scriptblock]::Create((irm https://github.com/BatchRouter/CopyWiz/releases/download/v0.3.0/install.ps1))) -Version v0.3.0`. Use `-InstallDir PATH` and `-NoPathUpdate` for a custom location. The `irm | iex` form accepts `COPYWIZ_INSTALL_DIR` and `COPYWIZ_NO_PATH_UPDATE=1`.
- To pin macOS or Linux to v0.3.0, download the [versioned shell installer](https://github.com/BatchRouter/CopyWiz/releases/download/v0.3.0/install.sh) and run `sh install.sh --version v0.3.0`.

## Quick start

<a id="use-it"></a>
<a id="see-it-go"></a>

The two command names, `copywiz` and `cwz`, have the same options. Copying a directory places its contents in the destination directory.

```powershell
cwz copy --verify ".\Photos" ".\Photos-backup"
cwz media C:\
```

```sh
cwz copy --verify ./Photos ./Photos-backup
cwz copy --json ./Photos ./Photos-backup
cwz media .
cwz --help
```

## Features

<a id="what-makes-it-fast"></a>

- **Copy strategy per file.** CopyWiz tries a same-volume copy-on-write clone where supported, then selects the operating system copy API, a buffered stream or parallel chunks based on file size, storage type and verification settings. Large copies on rotating or unknown storage use a sequential path.
- **Concurrency by storage route.** `cwz media` reports best-effort storage detection. CopyWiz selects a worker count automatically. `--adaptive` is an experimental option for tuning workers during a copy.
- **Check the bytes.** `--verify` compares BLAKE3 hashes for regular files. It reuses open handles where available and reads files back when the copy path needs it. `--json` returns counts, timings, errors and metadata notices for scripts.

### Embed it

- **Rust** uses `copywiz_core::copy(src, dst, &Options::default())` and returns a `Summary`.
- **C and other FFI users** link `copywiz.dll`, `libcopywiz.so` or `libcopywiz.dylib` with [copywiz.h](crates/copywiz-ffi/include/copywiz.h). The `cwz_copy` entry point accepts a cancellation handle and returns a JSON report.

### Known limits

CopyWiz preserves supported timestamps and permissions. Windows ACLs, owners and hard-link relationships on Windows, and Unix extended attributes are outside current preservation support. The native Windows copy path can carry NTFS alternate data streams, subject to destination filesystem support. Review the report when metadata matters.

## Research and benchmarks

<a id="the-race"></a>

Historical Windows 11 trials ran on a Ryzen 5 3600 with an NVMe SSD, a SATA HDD and Defender enabled. Values are median seconds to process exit from three cold-source-cache rounds. Use the complete rows when comparing tools.

| Workload | CopyWiz | robocopy /MT:8 | robocopy (one thread) | xcopy |
| --- | ---: | ---: | ---: | ---: |
| 3.65 GB movie, SSD → SSD | 1.93 | 1.94 | 1.96 | 2.14 |
| 18,573-file project, SSD → SSD | 3.55 | 2.89 | 8.72 | 9.54 (incomplete) |
| Same project, SSD → HDD | 28.44 | 42.19 | 64.95 | 61.27 (incomplete) |

The two incomplete xcopy rows each missed 961 files. On the HDD project, including the harness's post-exit flush raised CopyWiz to 63.2 s and robocopy /MT:8 to 78.7 s. On the HDD movie, the same profiles swung widely between rounds, with results ranging from 16 to 235 s. The published timings cover this Windows machine and software generation. Linux and macOS have correctness CI and the published set contains no comparable speed measurements.

The research page explains the Windows experiments that shaped the engine, how the benchmark checks output, and how to generate equivalent workload shapes. The CSV captures published medians. Original fixtures and per-run SQLite databases are absent from this repository. [Research and reproducibility](https://batchrouter.github.io/CopyWiz/research.html) · [Baseline CSV](site/results/windows-baseline.csv) · [Findings](FINDINGS.md) · [Harness](bench/bench.py)


Browse [CopyWiz research notes and published papers](research/) for the four development reports, the external work they discuss and the links to the measured data. The [CoreWiz research collection](https://github.com/BatchRouter/CoreWiz/tree/main/research/copywiz) includes the suite's CopyWiz study and evidence.

## Build from source

<a id="build"></a>

Install stable Rust with Cargo and your platform's native linker. On Windows this is the MSVC C++ build toolchain. On macOS run `xcode-select --install` if Command Line Tools are missing. On Debian or Ubuntu install `build-essential`. CopyWiz declares Rust 1.80 and uses current stable in CI. [Rust installation](https://rustup.rs)

```sh
git clone https://github.com/BatchRouter/CopyWiz.git
cd CopyWiz
cargo build --locked --profile dist-small -p copywiz-cli
cargo build --locked --release -p copywiz-ffi
cargo test --locked --release
```

The two commands are in `target/dist-small` and the shared library is in `target/release`. The engine, CLI and C API are in [crates/](crates/). [Release v0.3.0](https://github.com/BatchRouter/CopyWiz/releases/tag/v0.3.0)

## The Wiz family

| Tool | What it does | Command |
| --- | --- | --- |
| [SpaceWiz](https://github.com/BatchRouter/SpaceWiz) | See which files and folders use your disk | `spacewiz-scan` · `swz` |
| [SearchWiz](https://github.com/BatchRouter/SearchWiz) | Find files by name | `searchwiz-cli` · `srw` |
| [CopyWiz](https://github.com/BatchRouter/CopyWiz) | Copy and verify files | `copywiz` · `cwz` |

Browse the tools and installers at [StartWiz](https://batchrouter.github.io/StartWiz/).

## License

Use CopyWiz under either the [MIT License](LICENSE-MIT) or the [Apache License 2.0](LICENSE-APACHE). [BatchRouter](https://batchrouter.com)
