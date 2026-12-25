# What we have measured (living log)

(The project was called *zipline* with the command `zl` until 2026-12-12; benchmark labels and saved binaries such as `bench/bin/zl-v02*.exe` keep the old name.)

Machine: Ryzen 5 3600 (6 cores / 12 threads), 32 GB RAM, Windows 11, Defender real-time ON, no admin.
Disks:
- C: Kingston A2000 NVMe
- D:/F: WD SN570 NVMe
- E:/H: Seagate ST2000DM008 HDD (spanned/dynamic volume)
- N: NAS over SMB, 1 GbE

Datasets:
- `node`: real pnpm project, 18,573 files, 2,363 folders, 0.45 GB, links excluded.
- `movie`: one 3.65 GB x264 file.

Databases:
- `bench/results.db`: the main campaign (4 routes, solo + 5 rounds).
- `bench/dev.db`: development experiments (F: → F:, SSD).

Each claim below names its experiment.

## Small files on Windows

| Finding | Evidence | Status |
|---|---|---|
| **Pre-sizing the destination is decisive on NTFS.** CopyFileExW with COPY_FILE_DISABLE_PRE_ALLOCATION: 17.3–18.8 s instead of 3.1–3.5 s. Our own write loop without pre-sizing took 20–35 s; with `set_len(size)` first it takes **2.90–3.06 s**, slightly faster than CopyFileExW | manual sweeps, warm, 3 runs each | measured |
| The earlier explanation, "Defender caps our own writes", was **wrong**. It was missing pre-allocation | as above | superseded |
| **Reopening a just-written file is very slow** with Defender: verify by reopening took 23 s vs 3.2–3.6 s when hashing through open handles (CopyFileExW progress-callback handles, or our own read+write handle) | manual, warm | measured |
| **Closing handles on background threads makes things 6× slower** (17.5–18.2 s vs 2.9–3.0 s), the opposite of rustup's result | manual, warm | measured; cause unknown |
| Thread count (no reopen per file, v0.2e+): 4: 3.8 s, **8: 3.5 s, 16: 3.5 s**, 32: 13.7 s (collapse). With a reopen per file (dev-2) it collapsed already at 8 (9.0 s) | dev-5, dev-6 (cold, medians of 3) | measured |
| The 32-thread collapse is **not** caused by the copy API (CopyFile2 the same), how work is handed out (a shared in-order queue the same), or the reopen | dev-6, manual queue test | measured; cause unknown |
| COPY_FILE_DONT_REQUEST_DEST_WRITE_DAC and COPY_FILE_SKIP_ALTERNATE_STREAMS: no measurable gain | manual sweep | measured |
| Folder creation in parallel by depth level: mkdir phase 0.13–0.19 s → 0.07–0.09 s | manual, phase timer | measured |
| robocopy uses CopyFile2, NtQueryDirectoryFile, NtOpenFile/NtSetInformationFile and a Windows thread pool (its import table) | byte scan of Robocopy.exe | verified |
| Best so far vs robocopy, 18,573 files: warm, CopyWiz 2.90–3.23 s vs robocopy 2.82–2.99 s; cold, CopyWiz 3.42–3.55 s vs robocopy 2.89 s | dev-7, manual | measured |
| Folder-by-folder order is slightly faster than biggest-first at 4 threads (4.22 vs 4.48 s) | dev-2 | small effect |
| CopyFileExW keeps the modification time but sets the creation and access times to "now". Stamping them through the destination handle in its progress callback keeps all three without reopening the file | manual check + roundtrip test | verified |
| xcopy silently skips files with long paths: 961 of 18,573 missing, exit code 0 | campaign SSD→HDD solo | measured |
| **18,573 files SSD→HDD (v0.2), medians of 3, cold:** CopyWiz auto 28.4 s (26.8–30.6), -j16 32.0, -j4 49.1; robocopy /MT:8 42.2, /MT:32 43.6, single 65.0; xcopy 61.3 (skips files). Including the flush after the tool exits: CopyWiz 63.2 s vs robocopy /MT:8 78.7 s | dev-10 | measured |
| **18,573 files HDD→SSD (v0.2.1), medians of 3, cold:** CopyWiz -j4 11.8 s, -j16 12.9, auto (8) 15.0; robocopy /MT:32 11.9, /MT:8 13.2, single 23.3. One 3.65 GB file: every tool 31.9–33.5 s (the disk's ~113 MB/s read limit) | dev-11 | measured |
| **Reading a spinning source in on-disk order** (NTFS file ID from the directory listing, inode on Unix) with one shared in-order queue: 18,573 files HDD→SSD, medians of 5 — disk order 8 threads 12.2 s (12.0–12.9), 4 threads 12.1, 16 threads 11.9 (11.2–12.2); old walk order 13.2 s (10.4–16.4); shared queue without the sort 14.0; robocopy /MT:32 12.3 (12.0–13.8), /MT:8 14.0. Walk order on this tree steps backwards 13% of the time and travels ~200× more MFT distance than sorted order | dev-12, `order_probe.py` | measured; now automatic for spinning sources |
| On the HDD more threads help small files (auto and -j16 are close; -j4 is 1.7× slower). The OS can reorder many queued writes into fewer seeks | dev-10 | measured; mechanism is the usual explanation, not traced |

## Big files on Windows

| Finding | Evidence | Status |
|---|---|---|
| Parallel 16 MiB chunks are slower than one stream on every route measured: SSD→same SSD 3.4–3.7 s vs 1.98 s; SSD→HDD 88–128 s vs 18–30 s | dev-1, smoke test, campaign solo | measured |
| CopyFileExW with COPY_FILE_NO_BUFFERING: about the same speed (2.24 s), and the data is already on disk at exit (flush 0.01 s vs 0.75 s) | dev-1 | measured, SSD only |
| On the HDD, xcopy (15.5 s) and robocopy single (17.9 s) set the bar for one 3.65 GB file | campaign solo (single runs) | noisy |
| One 3.65 GB file SSD→HDD swings 16–235 s for the **same** tool between rounds (CopyWiz -j4 16.6–180 s, robocopy /MT:8 16.0–101.5 s, xcopy 25–235 s). Best runs of all tools land at 16–18 s. No ranking is possible from this data. Hypothesis (unverified): the drive (ST2000DM008, believed SMR) stalls while it rewrites its cache zone after earlier large writes | dev-10 (3 rounds, interleaved order) | measured spread; cause unknown |

## Size

| Build | zl.exe |
|---|---|
| v0.1 (clap, serde, panic=unwind, opt 3) | 972 KB |
| no clap | 618 KB |
| + panic=abort (dist profile) | 576 KB |
| + opt-level s except blake3 (dist-small) | 511 KB |
| + no serde (hand JSON) | 506 KB |
| v0.2 (+ disk detection, CopyFileExW callback, pipeline) | ~535 KB |

## Every OS (GitHub-hosted runners)

Medians of 5 shuffled rounds, seconds to exit, every copy checked (file count and bytes; the big file by SHA-256). Source and destination on the runner's own disk. Hosted runners are shared VMs with 3–4 CPUs, and their antivirus state is not controlled, so these show direction across OSes; the controlled numbers are in the sections above. Workflow: `.github/workflows/bench.yml`, script `bench/ci_bench.py`, run 49099416523 (2026-12-13).

| Runner | curl, 4,050 files: CopyWiz / best other | Nushell, 1,925 files: CopyWiz / best other | 1 GiB file: CopyWiz / best other |
|---|---|---|---|
| macOS 15 ARM64 | **0.437** / 0.488 cp -c | **0.313** / 0.339 cp -c | 0.018 / 0.009 cp -c (both clone) |
| macOS 15 Intel | **0.993** / 1.179 cp -c | **0.539** / 0.632 cp -c | 0.010 / 0.008 cp -c (both clone) |
| Ubuntu 24.04 x64 | **0.132** / 0.160 tar pipe | **0.051** / 0.077 tar pipe | 0.327 / 0.325 cp -a |
| Ubuntu 24.04 ARM64 | **0.058** / 0.073 tar pipe | **0.031** / 0.039 tar pipe | 0.225 / 0.224 cp -a |
| Windows Server 2022 x64 | **0.549** / 0.617 robocopy /MT:32 | **0.293** / 0.342 robocopy /MT:32 | 0.266 / 0.260 robocopy /MT:32 |
| Windows 11 ARM64 | **0.497** / 0.597 robocopy /MT:8 | **0.273** / 0.332 robocopy /MT:32 | 0.387 / 0.365 robocopy /MT:32 |

Also raced: rsync -a, ditto, plain cp -a on macOS, single-thread robocopy. CopyWiz wins every source-tree race on every runner. On the single big file every tool is within 2–22 ms of the best (a clone on macOS, `copy_file_range` on Linux, the OS copy on Windows), which is process-start noise.

## Network share (SMB NAS, 1 GbE)

| Finding | Evidence | Status |
|---|---|---|
| **1,925 files (Nushell source, 12.2 MB) SSD→NAS, runs without a stall:** CopyWiz -j 8/16/32 8.8–10.5 s (4.6–5.4 ms per file), -j 64 11.5–13.6 s; robocopy /MT:32 14.1–16.0 s (7.3–8.3 ms), /MT:64 14.1–14.9 s. CopyWiz is about 35–40% faster | `bench/nas_sweep.ps1`, 2026-12-13, 2 rounds, shuffled | measured |
| Every tool sometimes takes 120–150 s for the same copy (both robocopy /MT:8 runs, CopyWiz -j 8/16/32 once each). Runs are either ~10 s or ~130 s, nothing between, which points at the NAS rather than the copier | same | measured; cause unknown (NAS side) |
| The old 56 ms per file (v0.1, 18,573 files, 24 threads) is no longer seen: now 4.6–7 ms per file. Windows 24H2's SMB per-file slowdown against Samba servers was fixed in early 2026 (see `research/defender_and_smb_small_files.md`), which may explain it | same | measured now; the cause of the old number is unverified |
| **NAS→SSD, same 1,925 files:** CopyWiz -j 8 4.04/5.34 s, -j 16 4.64/5.58, -j 32 5.59/4.71; robocopy /MT:32 4.73/5.72, /MT:8 5.53 and one 106.6 s stall in which it left 5 files uncopied (run with /R:0, as in all benchmarks). Close to a tie; CopyWiz's best run is ~15% faster, and its retries kept every file | `bench/nas_sweep.ps1`, 2 rounds | measured |
| The share marks files whose names start with a dot as Hidden (Samba "hide dot files"). All 1,925 files arrive; a listing without hidden files shows 1,893 | `Get-ChildItem -Force` | verified |

## Linux (WSL2, ext4 on the WSL virtual disk)

| Finding | Evidence | Status |
|---|---|---|
| **18,573 files, ext4 → ext4, warm cache, medians of 3:** CopyWiz 0.3.0 auto 0.80 s (-j16 0.73, -j4 0.89); rsync -a 2.94; tar pipe 3.01; cp -a 3.51 (2.66–24.3). Including `sync` afterwards: CopyWiz 8.9 s (-j16 7.6), tar pipe 12.6, rsync 13.7, cp -a 15.2. All copies complete (18,573 files) | `wsl_bench.sh`, 2026-12-13, Linux 6.18 WSL2, 12 CPUs, coreutils 9.4, rsync 3.2.8 | measured |
| One 3.5 GB file: CopyWiz auto 19.0 s to exit (15.6–32.5), cp -a 25.6 (18.7–80.7), tar pipe 28.7, rsync 29.0; with sync, rsync 50.1, CopyWiz 53.4, tar 64.2, cp 68.7. Spread within each tool is larger than the gaps, so no ranking | same | noisy (WSL virtual disk write-back to the host) |
| **Real Linux server** (Linux 6.8 x86_64, 12 threads, NVMe ext4 + SATA HDD ext4, load average 17–24 from other work), 18,573 files, medians of 3, done / on disk: SSD→SSD CopyWiz 0.4 2.71/21.5 s, cp -a 14.89/28.5, rsync 8.60/18.9, tar 8.39/25.1; SSD→HDD CopyWiz 1.62/6.9, cp 5.29/9.3, rsync 7.01/12.0, tar 6.72/11.2; HDD→SSD CopyWiz 8.06/16.1, cp 7.28/23.6, rsync 9.67/22.0, tar 9.09/19.3. CopyWiz 0.3: 4.30/14.2, 1.79/6.5, 8.71/25.7. Source evicted per run with posix_fadvise(DONTNEED) | `bench/linux_route_bench.py`, `site/results/linux-server.csv`, 2026-12-13 | measured under load; "on disk" times noisy |
| **Linux client ↔ SMB NAS** (Linux 5.15 VM, 3 vCPUs, SMB 3.1.1, NAS host under heavy load), 1,925 files, medians of 2: to the NAS CopyWiz 0.4 42.1 s, 0.3 129.1, tar pipe 293.9, cp -a 288.0; from the NAS CopyWiz 0.4 4.5, 0.3 5.2, tar 46.6, cp 61.8. A first attempt with 18,573 files to the NAS took 1,242 s for CopyWiz 0.3 alone (67 ms per file) and was stopped | `bench/linux_route_bench.py`, `site/results/linux-network.csv`, 2026-12-13 | measured under load |
| Deleting files over the Linux SMB client can fail with "Directory not empty" when the server hides dot files (Samba "hide dot files"); the benchmark now moves such leftovers aside | observed on the NAS share | measured |
| WSL's virtual disk reports `rotational=1`, so CopyWiz treats it as a spinning disk (sequential big-file copies, disk-order reads). Harmless but conservative | `cwz media /tmp` | measured |

## Not yet measured

- HDD→SSD and NAS behaviour of v0.2, and a big file onto the HDD under steadier conditions.
- Linux and macOS speed. The code compiles for both, and `.github/workflows/build.yml` runs it on real runners.

## Windows Defender: the copying program's identity matters

| Finding | Evidence | Status |
|---|---|---|
| Defender (MsMpEng) CPU spent on copying the 18,573-file tree, summed over the copy + 40 s: **robocopy 6.7–6.9 core-s**, **python.exe (PSF-signed) 13.7**, **zl.exe (unsigned, new) 21.0–21.5**, the same for its CopyFileExW and its own write loop | `bench/defender_probe.ps1`, warm, 20 s settle before each run | measured |
| The copy API does **not** change Defender's cost. cwz 0.2.0, 8 threads: CopyFileExW 22.0 core-s, CopyFile2 21.4, CopyFile2 + skip ADS 20.9, + no dest write-DAC 20.9, + no offload 21.2, 16 threads 21.1. robocopy /MT:8 on the same run: 7.0–7.3. Wall time 3.2–3.4 s vs 2.65–3.09 s. So the gap is not how files are written; the remaining candidate is the process identity (Microsoft-signed 7, third-party signed python 13.7, unsigned 21) | `bench/defender_probe.ps1`, 2026-12-12, one run each | measured; identity link is inferred from 3 processes, not proven |
| **Same code, different signature:** robocopy.exe vs a byte-identical copy with one appended byte (the catalog signature no longer matches, so it runs unsigned), /MT:8, 18,573 files to the same SSD. Wall: signed 2.97–3.15 s, **unsigned copy 4.37–4.61 s**, CopyWiz (unsigned) 3.28–3.39 s. Defender CPU: signed 17.4 core-s in its clean slot; unsigned copy 138–168. Later slots overlapped the previous run's scans (signed rose to 130 after the unsigned run), so treat the CPU numbers as direction, not size | `bench/identity_probe.ps1`, 2026-12-13, 2 rounds, shuffled | measured; shows identity matters a lot |
| On equal footing (both unsigned), CopyWiz beats robocopy's own engine by about 25% on small files (3.3 s vs 4.5 s). The remaining gap to the in-box robocopy is the trust Windows gives to Microsoft-signed binaries, not the copy engine | same | measured (2 rounds) |
| **Writing new files from memory (no source file), 4,050 curl files, one thread, F: SSD:** Python 0.58–0.80 s, signed **and** as a byte-modified unsigned copy of the same `python.exe`; a minimal Rust program making the same calls 1.75–1.86 s. The Rust program's time did not change with: GNU vs MSVC toolchain, embedded version info + manifest, CreateFileW share mode (R/W vs R/W/D vs none), access mask, SQOS flags, CREATE_NEW vs CREATE_ALWAYS, pre-sizing, setting times, write order (sorted, walk, shuffled), or a 150 µs pause between files. Python's speed did not change with Rust's exact CreateFileW arguments (via ctypes). Reading a source file just before each write made the Rust program ~2× faster (0.92 s) | `write_probe.py`, `write_flags_probe.py`, `wprobe` (scratch), 2026-12-13, 2–3 rounds each | measured |
| **Same code, different host process:** the identical Rust write loop compiled as a DLL and called from `python.exe` wrote the 4,050 files in 0.62–0.63 s; compiled as its own `.exe` it took 1.80–1.83 s (3 rounds each, MSVC build, same machine and minutes). The cost follows the process image, not the code or its calls | `wdll` + `host.py` (scratch), 2026-12-13 | measured |
| So for third-party programs the cost of writing new files depends on the process, but not on its signature, toolchain or PE metadata. The cause (likely how Defender's behaviour monitoring classifies the process) needs admin-level tracing (WPR/ETW, Process Monitor) to confirm. The robocopy result above (Microsoft catalog-signed vs unsigned copy) shows Windows' own components are treated more leniently; a third-party signature (Python's PSF certificate) made no difference here | inference from the rows above | not verified |
| With Defender given time to finish the previous run, CopyWiz's own loop matches robocopy (2.91–2.99 s vs 2.77–2.87 s). Back to back, it takes 13–15 s because Defender is still working through the earlier output | defender_probe, dev-9 order analysis | measured |
| Implication: on Windows, much of the small-file gap to robocopy is the antivirus's trust in the binary, not the copy engine. The legitimate remedies are code-signing release builds and building their reputation, or the user's own Defender settings (Dev Drive performance mode). Evading the scanner is not an option | inference | hypothesis (signing not tested) |
