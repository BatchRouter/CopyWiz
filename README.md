<p align="center"><img src=".github/wiz-mark.svg" width="96" height="96" alt=""></p>
<h1 align="center">CopyWiz</h1>
<p align="center">Copy a folder, verify every byte, and see which file metadata made it to the other side.</p>

## Install

**[Download the universal installer for CopyWiz (.ewz)](https://github.com/BatchRouter/CopyWiz/releases/latest/download/CopyWiz-Setup.ewz)**

Windows x64 and ARM64 · macOS Intel and Apple Silicon · Linux x64 and ARM64.

Open the file with [ExeWiz](https://batchrouter.github.io/ExeWiz/). For several apps at once, use [StoreWiz](https://batchrouter.github.io/StoreWiz/). [Installer SHA-256 checksums](https://github.com/BatchRouter/CopyWiz/releases/latest/download/SHA256SUMS)


---

**Windows x64 and arm64**, from PowerShell 5.1 or later.

```powershell
irm https://batchrouter.github.io/CopyWiz/install.ps1 | iex
```

**macOS 11 or later · Intel or Apple Silicon, and Linux x64 or ARM64**

Use curl, sh, tar, install and sha256sum or shasum.

```sh
curl -fsSL https://batchrouter.github.io/CopyWiz/install.sh | sh
```

**Windows x64 or ARM64 · alternative with Scoop**

```powershell
scoop install https://raw.githubusercontent.com/BatchRouter/StartWiz/main/bucket/copywiz.json
```
These commands install the current public release and verify the downloaded package's [SHA-256 checksum](https://github.com/BatchRouter/CopyWiz/releases/latest/download/SHA256SUMS). The PowerShell script installs the desktop, both terminal commands and the C SDK in `%LOCALAPPDATA%\Programs\CopyWiz` and updates your user PATH. The macOS and Linux script installs the desktop and both terminal commands in `~/.local/bin`. If needed, add that directory to PATH with `export PATH="$HOME/.local/bin:$PATH"`.

Native packages and portable archives also include the C library and header. The macOS and Linux shell installer installs the commands and licenses.

<details>
<summary>All platform downloads and installer options</summary>

| System | Native packages | Portable archive |
| --- | --- | --- |
| Every system, with [ExeWiz](https://batchrouter.github.io/ExeWiz/) | [CopyWiz-Setup.ewz](https://github.com/BatchRouter/CopyWiz/releases/latest/download/CopyWiz-Setup.ewz) |  |
| Windows x64 | [Setup](https://github.com/BatchRouter/CopyWiz/releases/latest/download/copywiz-windows-x64-setup.exe) | [ZIP](https://github.com/BatchRouter/CopyWiz/releases/latest/download/copywiz-windows-x64.zip) |
| Windows arm64 | [Setup](https://github.com/BatchRouter/CopyWiz/releases/latest/download/copywiz-windows-arm64-setup.exe) | [ZIP](https://github.com/BatchRouter/CopyWiz/releases/latest/download/copywiz-windows-arm64.zip) |
| macOS Universal (Apple Silicon and Intel) | [DMG](https://github.com/BatchRouter/CopyWiz/releases/latest/download/copywiz-macos-universal.dmg) · [PKG](https://github.com/BatchRouter/CopyWiz/releases/latest/download/copywiz-macos-universal.pkg) | [TAR.GZ](https://github.com/BatchRouter/CopyWiz/releases/latest/download/copywiz-macos-universal.tar.gz) |
| macOS Apple Silicon | [DMG](https://github.com/BatchRouter/CopyWiz/releases/latest/download/copywiz-macos-apple-silicon.dmg) · [PKG](https://github.com/BatchRouter/CopyWiz/releases/latest/download/copywiz-macos-apple-silicon.pkg) | [TAR.GZ](https://github.com/BatchRouter/CopyWiz/releases/latest/download/copywiz-macos-apple-silicon.tar.gz) |
| macOS Intel | [DMG](https://github.com/BatchRouter/CopyWiz/releases/latest/download/copywiz-macos-intel.dmg) · [PKG](https://github.com/BatchRouter/CopyWiz/releases/latest/download/copywiz-macos-intel.pkg) | [TAR.GZ](https://github.com/BatchRouter/CopyWiz/releases/latest/download/copywiz-macos-intel.tar.gz) |
| Linux x64 | [DEB](https://github.com/BatchRouter/CopyWiz/releases/latest/download/copywiz-linux-x64.deb) · [RPM](https://github.com/BatchRouter/CopyWiz/releases/latest/download/copywiz-linux-x64.rpm) | [AppImage](https://github.com/BatchRouter/CopyWiz/releases/latest/download/copywiz-linux-x64.AppImage) · [TAR.GZ](https://github.com/BatchRouter/CopyWiz/releases/latest/download/copywiz-linux-x64.tar.gz) |
| Linux arm64 | [DEB](https://github.com/BatchRouter/CopyWiz/releases/latest/download/copywiz-linux-arm64.deb) · [RPM](https://github.com/BatchRouter/CopyWiz/releases/latest/download/copywiz-linux-arm64.rpm) | [AppImage](https://github.com/BatchRouter/CopyWiz/releases/latest/download/copywiz-linux-arm64.AppImage) · [TAR.GZ](https://github.com/BatchRouter/CopyWiz/releases/latest/download/copywiz-linux-arm64.tar.gz) |

- Windows Setup installs for the current user, adds CopyWiz to the Start menu, updates PATH and registers an uninstaller.
- The Windows executables and Setup are unsigned, so SmartScreen may show a prompt. Each release lists SHA-256 checksums so you can verify a download first.
- On macOS, open the disk image and launch `CopyWiz.pkg`, or download the PKG directly. The package installs in `/usr/local` and may request an administrator password. The installer package is unsigned and the binaries are ad-hoc signed.
- On Debian or Ubuntu, install the downloaded package with `sudo apt install ./copywiz-linux-x64.deb`. On Fedora, run `sudo dnf install ./copywiz-linux-x64.rpm`. Substitute the arm64 file name on an arm64 system.
- To use the Linux AppImage, make it executable with `chmod +x` and open it. It needs no installation or administrator rights. Run `./copywiz-linux-x64.AppImage cwz` for the terminal command. If your system has no FUSE, add `--appimage-extract-and-run` as the first argument. AppImage tools such as [AppManager](https://github.com/kem-a/AppManager) and [AppImageUpdate](https://github.com/AppImageCommunity/AppImageUpdate) can update it to the latest release.
- To pin Windows to v0.5.10, use `& ([scriptblock]::Create((irm https://github.com/BatchRouter/CopyWiz/releases/download/v0.5.10/install.ps1))) -Version v0.5.10`. Use `-InstallDir PATH` and `-NoPathUpdate` for a custom location. The `irm | iex` form accepts `COPYWIZ_INSTALL_DIR` and `COPYWIZ_NO_PATH_UPDATE=1`.
- To pin macOS or Linux to v0.5.10, download the [versioned shell installer](https://github.com/BatchRouter/CopyWiz/releases/download/v0.5.10/install.sh) and run `sh install.sh --version v0.5.10`.

</details>

[Website](https://batchrouter.github.io/CopyWiz/) · [Downloads](https://github.com/BatchRouter/CopyWiz/releases) · [Docs](https://batchrouter.github.io/DocWiz/copywiz/) · [Contribute](CONTRIBUTING.md)

![CopyWiz copies a Photos folder and reports three verified files with zero mismatches.](docs/media/readme.png)

In this generated example, `cwz copy --verify ./Photos ./Photos-verified` reports `verified: 3 files, 0 mismatches` with CopyWiz 0.3.0 on Windows.

## Quick start

<a id="use-it"></a>
<a id="see-it-go"></a>

### Desktop

Run `cwz desktop`, or open CopyWiz from the Windows Start menu after using Setup. From a portable archive, extract it and run `copywiz-desktop` (`copywiz-desktop.exe` on Windows).

Choose a file or folder, then choose the existing folder where the copy should go. Keep the original name or enter a new one. Open **Copy options** to enable **Check every copied byte with BLAKE3**, select metadata to keep, or adjust the worker count. Select **Copy**. While it runs, the window shows the current file, the files and bytes that are done and left, the time that is left, and a graph of the speed. You can pause the copy or stop it. The verification and metadata report follows when it finishes.

The desktop stages transfers on the destination filesystem, then places completed copies under a new name. It refuses to overwrite a file or merge into an existing folder. Cancellation waits for in-flight file operations and discards the staged copy. The destination filesystem must support renaming without replacement.

#### Paste with CopyWiz in your file manager

Turn on **Paste with CopyWiz** in the window, or run `copywiz-desktop --take-over on`. Turn it off the same way, and CopyWiz removes what it added. The Windows uninstaller does this for you. On Linux, turn it off before you remove CopyWiz.

| File manager | Ctrl+V | Right-click menu |
|---|---|---|
| Nemo with the package python-nemo | CopyWiz | Paste with CopyWiz |
| Nemo | Nemo | Paste with CopyWiz |
| Nautilus | Nautilus | Scripts, Paste with CopyWiz |
| Dolphin in an X11 session | Dolphin | Paste with CopyWiz |
| Explorer | Windows | Paste with CopyWiz (Windows 11: under "Show more options") |
| Finder | macOS | Not yet |

A window with the progress opens when the copy takes longer than a moment. On Linux, a file whose name is taken gets a new name next to the old one. Windows asks what to do.

In a Wayland session, CopyWiz can read the clipboard on GNOME and Cinnamon. KDE Plasma and most others only show it to X11 programs whose window is in front. So Dolphin gets no menu line there, Ctrl+V stays with Nemo, and a menu line that is there from before says that nothing was pasted. Log in to an X11 session to use them.

### Terminal

The two command names, `copywiz` and `cwz`, have the same options. Run this from the parent of an existing `Photos` folder. Pick a fresh destination for the example. CopyWiz places the folder's contents directly inside the destination.

```powershell
cwz copy --verify ".\Photos" ".\Photos-verified"
cwz media C:\
```

```sh
cwz copy --verify ./Photos ./Photos-verified
cwz copy --json ./Photos ./Photos-report
cwz sync --dry-run --json ./Photos ./Photos-backup
cwz sync --verify ./Photos ./Photos-backup
cwz media .
cwz --help
```

For a disposable demo, make a `Photos` folder in an empty directory and place any three small text files in it before running the verified copy. The final `verified` line reports how many regular files passed and how many mismatched. Use `cwz media` to see what CopyWiz detects about a path's storage.

## Features

- **Sync one folder into another.** `cwz sync SRC DST` adds new files and replaces changed ones. Files that are only in `DST` stay. `--dry-run` shows what would be copied and writes nothing. Files with the same size and modification time are left alone; when only the time differs, their contents are compared. `--verify` compares all files of equal size by BLAKE3 and checks each copy before it replaces anything. `--json` prints the result as JSON. Each file is written beside its name and moved there when it is complete. Links and special files in `SRC` are skipped. If two source names lead to one existing destination name, rename one source entry before retrying. A link in `DST` under a name that `SRC` has, or a file where a folder goes, stops the sync before anything is written.

<a id="what-makes-it-fast"></a>

- **Copy strategy per file.** CopyWiz tries a same-volume copy-on-write clone where supported, then selects the operating system copy API, a buffered stream or parallel chunks based on file size, storage type and verification settings. Large copies on rotating or unknown storage use a sequential path.
- **Reads hard drives in disk order.** When the source is a spinning disk, CopyWiz reads files in the order they sit on the disk (NTFS file ID or inode), which cuts seeking. Copying 18,573 files from a hard drive took 12.7 s instead of 15.6 s.
- **Concurrency by storage route.** `cwz media` reports best-effort storage detection. CopyWiz selects a worker count automatically. `--adaptive` is an experimental option for tuning workers during a copy.
- **Check the bytes.** `--verify` compares BLAKE3 hashes for regular files. It reuses open handles where available and reads files back when the copy path needs it. The read may come from the system's file cache, so it does not prove that the data has reached the drive.
- **Read the copy report.** Review counts, timings, errors and metadata notices. Add `--json` for a report that scripts can parse.

### Embed it

- **Rust** uses `copywiz_core::copy(src, dst, &Options::default())` and returns a `Summary`.
- **C and other FFI users** link `copywiz.dll`, `libcopywiz.so` or `libcopywiz.dylib` with [copywiz.h](crates/copywiz-ffi/include/copywiz.h). The `cwz_copy` entry point accepts a cancellation handle and returns a JSON report.

### Known limits

CopyWiz preserves supported timestamps and permissions. Windows ACLs, owners and hard-link relationships on Windows, and Unix extended attributes are outside current preservation support. Setuid and setgid bits on files are left out and reported. The native Windows copy path can carry NTFS alternate data streams, subject to destination filesystem support. Sparse files may be written out in full. Review the report when metadata matters.

When you copy into an existing folder, a link that is in the way of a copied file or folder is replaced, so nothing is written outside the destination. The same goes for a file with more than one name (hard link): the copy gets its own file and the other names keep the old contents. Folders that were already there keep their permissions and dates. If the destination you name is itself a link to a file, the link stays and the file it leads to is replaced.

On a drive without hard links, such as FAT or exFAT, files that are hard links to each other become separate files, and the report says so.

A file that replaces another is first written next to it under a temporary name that starts with `.copywiz-`, and moved over it when it is complete. The drive needs room for both, you need the right to change the folder, and a crash can leave the temporary file behind. Two files whose names the destination drive cannot tell apart, such as `a.txt` and `A.txt` on many USB sticks, do not replace each other: the second one is reported as an error.

## Research and benchmarks

<a id="the-race"></a>

**Every OS.** The `bench` workflow races CopyWiz against each system's own tools on six GitHub-hosted runners: macOS 15 ARM64 and Intel, Ubuntu 24.04 x64 and ARM64, and Windows x64 and ARM64. The rivals are cp, `cp -c` clones, ditto, rsync, tar and robocopy. CopyWiz finished first in every source-tree race. Medians of five, in seconds, against the fastest other tool on each runner:

| Runner | curl tree (4,050 files) | Nushell tree (1,925 files) | 1 GiB file |
| --- | ---: | ---: | ---: |
| macOS 15 ARM64 | **0.437** vs 0.488 | **0.313** vs 0.339 | 0.018 vs 0.009 (both clone) |
| macOS 15 Intel | **0.993** vs 1.179 | **0.539** vs 0.632 | 0.010 vs 0.008 (both clone) |
| Ubuntu 24.04 x64 | **0.132** vs 0.160 | **0.051** vs 0.077 | 0.327 vs 0.325 |
| Ubuntu 24.04 ARM64 | **0.058** vs 0.073 | **0.031** vs 0.039 | 0.225 vs 0.224 |
| Windows Server 2022 x64 | **0.549** vs 0.617 | **0.293** vs 0.342 | 0.266 vs 0.260 |
| Windows 11 ARM64 | **0.497** vs 0.597 | **0.273** vs 0.332 | 0.387 vs 0.365 |

Hosted runners are shared virtual machines, so treat these as direction across operating systems. On the big file every tool came within 2–22 ms of the best.

**One Windows PC.** Windows 11 on a Ryzen 5 3600 with an NVMe SSD, a SATA HDD and Defender enabled. Values are median seconds to process exit with cold-source-cache preparation: three rounds, or five for HDD → SSD.

| Workload | CopyWiz | robocopy /MT:8 | robocopy (one thread) | xcopy |
| --- | ---: | ---: | ---: | ---: |
| 3.65 GB movie, SSD → SSD | 1.93 | 1.94 | 1.96 | 2.14 |
| 18,573-file project, SSD → SSD | 3.55 | **2.89** | 8.72 | 9.54 (incomplete) |
| Same project, SSD → HDD | **28.44** | 42.19 | 64.95 | 61.27 (incomplete) |
| Same project, HDD → SSD | **12.70** | 15.21 | | |

- **HDD → SSD:** robocopy /MT:32 took 13.95 s, and CopyWiz 0.3, before disk-order reading, 15.56 s.
- **NAS over 1 GbE:** to the NAS, 1,925 files took 8.8–10.5 s with CopyWiz against 14.1–16.0 s with robocopy /MT:32 or /MT:64. From the NAS it was 4.0–5.3 s against 4.7–5.7 s.
- **Incomplete xcopy runs** missed 961 files.
- **Where robocopy leads:** between SSDs on small files. Tests trace that gap to how Windows Defender treats each copying program, not to the copy calls; the [findings](FINDINGS.md) have the details.
- **Linux on ext4 (WSL2):** CopyWiz copied the project in 0.80 s, against 2.94 s for rsync and 3.51 s for `cp -a`.

**Linux on real hardware.** A busy home server (load average 17–24 on 12 threads, NVMe SSD and SATA HDD, both ext4) copied the same 18,573-file project. Medians of three, in seconds, done / on disk:

| Route | CopyWiz 0.4 | cp -a | rsync -a | tar pipe |
| --- | ---: | ---: | ---: | ---: |
| SSD → SSD | **2.71** / 21.5 | 14.89 / 28.5 | 8.60 / **18.9** | 8.39 / 25.1 |
| SSD → HDD | **1.62** / **6.9** | 5.29 / 9.3 | 7.01 / 12.0 | 6.72 / 11.2 |
| HDD → SSD | 8.06 / **16.1** | **7.28** / 23.6 | 9.67 / 22.0 | 9.09 / 19.3 |

The load makes these indicative. [Linux server CSV](site/results/linux-server.csv)

**Linux to a NAS over SMB.** A Linux client copied 1,925 files to and from the same NAS. CopyWiz took **42 s** to the NAS against 288 s for `cp -a` and 294 s for a tar pipe. From the NAS it took **4.5 s** against 62 s and 47 s. Medians of two; the NAS host was under heavy load. [Linux network CSV](site/results/linux-network.csv)

The published CSV captures the available medians. The research page describes the output checks and how to rerun the method with freshly generated files of similar shapes. The original fixtures and per-run SQLite databases were local to the trials. [Research and reproducibility](https://batchrouter.github.io/CopyWiz/research.html) · [Windows CSV](site/results/windows-baseline.csv) · [Cross-OS CSV](site/results/cross-os-ci.csv) · [Findings](FINDINGS.md) · [Harness](bench/bench.py)

Read the four development reports and their cited papers in the [CopyWiz research index](research/README.md). The [CoreWiz research collection](https://github.com/BatchRouter/CoreWiz/tree/main/research/copywiz) includes the suite's CopyWiz study and evidence.

## Build from source

The release workflow pins [BuildWiz 1.8.2](https://github.com/BatchRouter/BuildWiz/releases/tag/v1.8.2). Use the same revision when checking CopyWiz packaging locally.

<a id="build"></a>

Install stable Rust with Cargo and your platform's native linker. On Windows this is the MSVC C++ build toolchain. On macOS run `xcode-select --install` if Command Line Tools are missing. On Debian or Ubuntu install `build-essential`. The engine and the C library declare Rust 1.80, the programs 1.92, and BuildWiz pins the version for the releases. [Rust installation](https://rustup.rs)

```sh
git clone https://github.com/BatchRouter/CopyWiz.git
cd CopyWiz
cargo build --locked --profile dist-small -p copywiz-cli
cargo build --locked --release -p copywiz-ffi
cargo test --locked --release
```

The two commands are in `target/dist-small` and the shared library is in `target/release`. Build the desktop with Rust 1.92 or newer using `cargo build --locked --profile desktop-dist -p copywiz-desktop`. Run the resulting `target/desktop-dist/copywiz-desktop` (add `.exe` on Windows), or place it beside the two terminal commands to use `cwz desktop`. Linux desktop builds need the system EGL, OpenGL, Wayland, X11 and xkbcommon development libraries. The [desktop, engine, CLI and C API are in crates/](crates/).

To see changes in the window while you write them, use [live mode](https://github.com/BatchRouter/CoreWiz/blob/dev/AI/instructions/live.md) from CoreWiz.

## The Wiz family

| Tool | What it does | Command |
| --- | --- | --- |
| [SpaceWiz](https://batchrouter.github.io/SpaceWiz/) | See which files and folders use your disk | `spacewiz-scan` · `swz` |
| [SearchWiz](https://batchrouter.github.io/SearchWiz/) | Find files by name | `searchwiz-cli` · `srw` |
| [ZipWiz](https://batchrouter.github.io/ZipWiz/) | Create, inspect, verify and extract archives | `zwz` |
| [McpWiz](https://batchrouter.github.io/McpWiz/) | Use the Wiz file tools from an MCP client | `mcpwiz` |

Browse the tools and installers at [StartWiz](https://batchrouter.github.io/StartWiz/) or find shared code and research at [CoreWiz](https://batchrouter.github.io/CoreWiz/).

## License

Use CopyWiz under either the [MIT License](LICENSE-MIT) or the [Apache License 2.0](LICENSE-APACHE). [BatchRouter](https://batchrouter.com)
