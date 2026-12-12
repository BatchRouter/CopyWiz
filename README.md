<h1 align="center"><img src="site/assets/copywiz.svg" width="48" height="48" alt=""><br>CopyWiz</h1>
<p align="center"><strong>Copy at full speed.</strong></p>
<p align="center">
  A tiny file copier for Windows, macOS and Linux that picks the quickest way to move every file,<br>
  checks every byte if you ask, and tells you exactly what arrived.
</p>
<p align="center">
  <a href="#install"><strong>Get CopyWiz</strong></a>
  · <a href="https://linkek.github.io/CopyWiz/">Website</a>
  · <a href="#the-race">Benchmarks</a>
  · <a href="#embed-it">Use it from your own code</a>
</p>

## Install

**Windows** (PowerShell, works with any execution policy):

```powershell
irm https://linkek.github.io/CopyWiz/install.ps1 | iex
```

**macOS and Linux:**

```sh
curl -fsSL https://linkek.github.io/CopyWiz/install.sh | sh
```

Both check the download against [SHA256SUMS](https://github.com/Linkek/CopyWiz/releases/latest/download/SHA256SUMS) before installing, then put `copywiz` and `cwz` on your PATH (Windows: `%LOCALAPPDATA%\Programs\CopyWiz`; macOS/Linux: `~/.local/bin`).

Prefer to download by hand? Every package has both names plus the C library and header:

| System | Package | Portable |
| --- | --- | --- |
| Windows x64 | [PowerShell installer](https://github.com/Linkek/CopyWiz/releases/latest/download/install.ps1) | [ZIP](https://github.com/Linkek/CopyWiz/releases/latest/download/copywiz-windows-x64.zip) |
| macOS (Apple Silicon + Intel) | [Shell installer](https://github.com/Linkek/CopyWiz/releases/latest/download/install.sh) | [Universal](https://github.com/Linkek/CopyWiz/releases/latest/download/copywiz-macos-universal.tar.gz) · [Apple Silicon](https://github.com/Linkek/CopyWiz/releases/latest/download/copywiz-macos-apple-silicon.tar.gz) · [Intel](https://github.com/Linkek/CopyWiz/releases/latest/download/copywiz-macos-intel.tar.gz) |
| Linux x64 | [DEB](https://github.com/Linkek/CopyWiz/releases/latest/download/copywiz-linux-x64.deb) · [RPM](https://github.com/Linkek/CopyWiz/releases/latest/download/copywiz-linux-x64.rpm) | [Tar archive](https://github.com/Linkek/CopyWiz/releases/latest/download/copywiz-linux-x64.tar.gz) |
| Linux arm64 | [DEB](https://github.com/Linkek/CopyWiz/releases/latest/download/copywiz-linux-arm64.deb) | [Tar archive](https://github.com/Linkek/CopyWiz/releases/latest/download/copywiz-linux-arm64.tar.gz) |

- **A downloaded `install.ps1` refuses to run?** Windows blocks unsigned scripts from the internet under the common `RemoteSigned` policy. Run it as `powershell -ExecutionPolicy Bypass -File .\install.ps1`, or `Unblock-File .\install.ps1` first, or just use the one-liner above.
- **Pick a version:** `& ([scriptblock]::Create((irm https://linkek.github.io/CopyWiz/install.ps1))) -Version v0.2.1` on Windows, or `sh install.sh --version v0.2.1`.
- **Other options (Windows):** `-InstallDir PATH`, `-NoPathUpdate` (or `COPYWIZ_INSTALL_DIR`, `COPYWIZ_NO_PATH_UPDATE=1` with the one-liner).
- **Unsigned binaries:** Windows SmartScreen may ask once; macOS builds are ad-hoc signed without notarization.

Or build it yourself with [Rust](https://rustup.rs): `cargo build --profile dist-small -p copywiz-cli`.

## See it go

```
$ cwz copy ~/Projects /mnt/backup/Projects
18573 files, 448.9 MB in 3.55s (126 MB/s, 8 threads, Ssd -> Ssd)
```

## What makes it fast

CopyWiz doesn't have one trick. It has a ladder of them, and it picks a rung for every single file:

| Rung | What happens | When |
| --- | --- | --- |
| 🪄 **Clone** | The filesystem shares the blocks. Nothing is copied at all. | Same volume on ReFS / Dev Drive, APFS, Btrfs, XFS |
| 🚀 **OS copy** | The operating system's own copy engine, with timestamps stamped mid-copy (no reopening files). | Most files |
| 🧵 **Own stream** | CopyWiz reads and writes itself, pre-sizing the file first, hashing as it goes. | `--verify`, or when the OS copy can't |
| 🧩 **Parallel chunks** | One huge file split into pieces copied at once. | Fast SSDs and network shares (not Windows, where the OS engine already does this) |

And it looks before it leaps:

- **It knows your disks.** SSD, spinning hard disk or network share is detected without admin rights (`cwz media D:\`). Hard disks get calm, sequential streams instead of a seek storm.
- **The right number of helpers.** Too many threads just queue on the same locks; CopyWiz picks a count that measured fastest for your kind of disk.
- **Proof, not hope.** `--verify` hashes every file with BLAKE3 through handles that are already open, so it costs about 10% extra instead of a second full read.
- **No silent losses.** Every run lists what couldn't be carried over, and briefly retries the hiccups that network shares and antivirus scanners cause.

## The race

Measured on Windows 11 (Ryzen 5 3600, NVMe SSD, SATA HDD, Defender on), cold cache, median of 3 rounds. Lower is better.

| Race | CopyWiz | robocopy /MT:8 | robocopy (1 thread) | xcopy |
| --- | --- | --- | --- | --- |
| One 3.65 GB movie, SSD → SSD | **1.93 s** | 1.94 s | 1.96 s | 2.14 s |
| 18,573-file node project, SSD → SSD | 3.55 s | **2.89 s** | 8.72 s | 9.54 s ⚠️ skipped 961 files |
| Same project, SSD → hard disk | **28.4 s** | 42.2 s | 65.0 s | 61.3 s ⚠️ skipped 961 files |

Honest notes:

- On the hard disk every tool returns before the disk has finished writing its cache. Counting that flush too, CopyWiz takes 63 s and robocopy /MT:8 79 s: still ahead, by less.
- One big movie onto the hard disk is not in the table: the same tool took anywhere from 16 s to 235 s between rounds, so the numbers say more about the disk than the tools.

- robocopy still wins on small files on an SSD. Most of the gap is Windows Defender: it spends about 3× more CPU checking files written by a brand-new unsigned program than by Microsoft's own tool. Code-signing and more tuning are next.
- robocopy and xcopy only exist on Windows. CopyWiz runs the same everywhere; Linux and macOS speed runs are still to come.
- Everything (method, datasets, every single run) lives in [`bench/`](bench) and [`FINDINGS.md`](FINDINGS.md).

## Use it

```
cwz copy SRC DST              # a file, or a folder's contents, into DST
cwz copy --verify SRC DST     # ...and prove every byte arrived
cwz copy --json SRC DST       # a machine-readable report
cwz media PATH...             # SSD, Rotational, Network or Unknown?
cwz copy --adaptive SRC DST   # experimental: tune the number of parallel copies while copying
cwz --help                    # every option, including the tuning knobs
```

## Embed it

- **Rust:** `copywiz_core::copy(src, dst, &Options::default())` returns a `Summary` with counts, timings and anything that couldn't be preserved.
- **C, C++, C#, Python, Go and friends:** link `copywiz.dll` / `libcopywiz.so` / `libcopywiz.dylib` and include [`copywiz.h`](crates/copywiz-ffi/include/copywiz.h). One call, `cwz_copy`, with a cancel handle and the full report as JSON.

## Build

```
cargo build --profile dist-small -p copywiz-cli   # the smallest copywiz / cwz
cargo build --release -p copywiz-ffi              # the library
cargo test --release
```

| Folder | What's inside |
| --- | --- |
| `crates/copywiz-core` | the engine: planner, copy primitives, disk detection, metadata |
| `crates/copywiz-cli` | the `copywiz` / `cwz` command |
| `crates/copywiz-ffi` | the C library |
| `bench/` | the benchmark harness and its SQLite results |
| `site/` | the website |

## Known limits

Windows ACLs and owners, Unix extended attributes and hard links on Windows aren't copied yet; NTFS alternate data streams survive through the OS-copy rung. Every run's report says so, so nothing is lost silently.

## The Wiz family

| Tool | What it does | Command |
| --- | --- | --- |
| [SpaceWiz](https://github.com/Linkek/SpaceWiz) | See what's filling your disk | `spacewiz-scan` · `swz` |
| [FindWiz](https://github.com/Linkek/FindWiz) | Find any file by name, instantly | `findwiz-cli` · `fwz` |
| **CopyWiz** | Copy it all, fast | `copywiz` · `cwz` |
