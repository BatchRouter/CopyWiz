# Windows copy gap deep dive: CopyWiz 3.4 s vs robocopy /MT 2.9 s (Defender on)

Date: 2026-12-12. Research only; nothing built or run, except a read-only `grep -a` of the in-box binaries on this machine (Windows 10.0.26200.9711).

Reliability tags:
- [A] Microsoft official docs (Learn / WDK)
- [B] Microsoft engineering blog, or credible third-party reverse engineering
- [C] Community, forum or anecdote
- [L] Local observation (string scan of robocopy.exe, ntdll.dll, KernelBase.dll on the user's machine; imports and strings only, not a disassembly)
- [U] My inference or unverified. Treat as a hypothesis to test.

Arithmetic first: 21 core-s / 18,573 files = 1.13 ms of Defender CPU per file for CopyWiz. Python is 0.75 ms and robocopy 0.38 ms. Defender burns about 6 cores for 3.4 s, so on a normal desktop CPU it competes with the copy workers for cores. Cutting Defender work per file is worth more than shaving user-mode cost. Path parsing is microseconds per file, so it cannot explain a 0.5 s gap.

---------------------------------------------------------------------------
## 0. Key local finding: what robocopy.exe actually imports [L]

A `grep -a -o` over `C:\Windows\System32\robocopy.exe` found these names:
- Copy: `CopyFile2`. NOT `CopyFileExW`/`CopyFileW`, `WriteFile`, `ReadFile`, `SetEndOfFile` or `SetFileInformationByHandle`. So robocopy has no write loop and no explicit pre-sizing. Its data path is CopyFile2 only.
- Threading: `CreateThreadpool`, `CreateThreadpoolWork`, `SubmitThreadpoolWork`, `CloseThreadpoolWork`, `SetThreadpoolThreadMaximum`, `CreateThreadpoolCleanupGroup`, `CloseThreadpoolCleanupGroupMembers`, `CreateThreadpoolTimer`. So a private pool with its own cleanup group and a thread maximum, which matches the premise. It does not appear to call `SetThreadpoolThreadMinimum`.
- Enumeration and metadata: `NtQueryDirectoryFile`, `FindFirstFileW` (both), `NtOpenFile` (probably relative opens), `NtQueryInformationFile`, `NtSetInformationFile`, `NtQueryVolumeInformationFile`, `NtQuerySecurityObject`/`NtSetSecurityObject`, `NtQueryEaFile`/`NtSetEaFile`, `GetFileInformationByHandle`, `CreateFileW`, `DeviceIoControl`, `BackupRead`/`BackupWrite`, `SetFileTime`.
- ntdll.dll and KernelBase.dll both contain the string `NtCopyFileChunk` [L]. Consistent with [A] "NtCopyFileChunk is used internally by CopyFile for most forms of copy".

Implications [U]:
1. Robocopy's fast path is `CopyFile2`, which on Windows 11 22H2+ goes through `NtCopyFileChunk`. That is the kernel copy path with the IRP copy-information extension that AV filters can recognize (section 1.4). If CopyWiz calls `CopyFileExW`, KernelBase may route it to the same engine, but that is unverified. CopyWiz's own write loop does NOT get the copy tag. Verify the first by tracing both; see test T1.
2. Robocopy's `SetFileTime` is probably called on the handle inside the CopyFile2 progress callback, as CopyWiz does. Unverified.
3. "Pre-allocation is decisive" fits CopyFile2's documented default: `COPY_FILE_DISABLE_PRE_ALLOCATION (0x04000000)` exists, so pre-allocation is on by default [A, Learn COPYFILE2_EXTENDED_PARAMETERS]. Robocopy gets it for free. Python's `shutil.copyfile` on 3.12+ also uses CopyFile2 [U, from memory, unverified], so its 14 vs robocopy's 7 probably comes from what happens after the copy (`copystat` / `os.utime` reopen by path; you already measured that reopening is very slow) or from process identity.

---------------------------------------------------------------------------
## 1. How Defender decides how much to scan files a process writes

### 1.1 Documented [A]
- Real-time protection (RTP) is on-access. Standard mode is "Open now, scan now": the scan runs synchronously during the open. Performance mode (Dev Drive only) is "Open now, scan later": scans are deferred until after the open completes. (Learn: "Protect Dev Drive using performance mode", page updated 2026-12-05.)
- Performance mode needs: a trusted Dev Drive (ReFS), RTP on, platform 4.18.2303.8+, Defender as the primary AV, and Windows 11. It does not change NTFS volumes such as C:. Microsoft says it gives "significantly better protection than other performance tuning methods, such as using folder exclusions, which block security scans altogether."
- Microsoft says it does NOT address high MsMpEng CPU. For that, use Performance Analyzer and contextual exclusions.
- Dev Drive claims: up to ~30% better build times with Defender perf mode [A, Windows blog 2023-06]. A separate Microsoft devblog reports 32% from Dev Drive and 42% with Copy-on-Write linking on one large C# repo [B].
- Filter Manager turns off all filters on a Dev Drive except AV-altitude filters (320000-329999) and any on the allow list. WdFilter attaches by default [A].
- Troubleshoot-performance page [A] lists these CPU drivers:
  1. Unsigned binaries trigger an RTP scan on launch. Fix: sign them, submit to the Microsoft Security Intelligence portal, or add an allow indicator. This is only about launching binaries, not about files a signed or unsigned process writes.
  2. Complex or obfuscated formats cost more.
  3. Behavior Monitoring (BM) and Network Real-time Inspection (NRI) cost CPU even when a path exclusion exists. This is documented evidence that a per-process overhead exists beyond file scanning. For .exe/.dll the preferred workaround is a file-hash or certificate allow indicator, then a process+path exclusion.
  4. File-hash computation (needed for file indicators) adds copy overhead. Microsoft's example is copying large files off a network share.
- Allow indicators need Defender for Endpoint (P1/P2) and are an enterprise admin action. A consumer app cannot rely on them [A, per the indicators docs the troubleshooting page links to; not re-read].
- A process exclusion tells Defender to skip files the process opens, and the exe itself needs a separate exclusion [A]. It is an admin or user action only. Out of scope as a shipping strategy. Only useful as a diagnostic ceiling (test T3).
- Performance Analyzer: `New-MpPerformanceRecording`, then `Get-MpPerformanceReport -TopScans -TopProcesses -TopPaths -TopExtensions` (also `-Raw`). It reports per-scan count, duration, path, process and scan "reason". It is the right tool to see how many scans each copier triggers [A]. The exact reason enum values are NOT documented in anything I found.

### 1.2 Reverse-engineering of WdFilter [B, n4r1b 2020, Windows 10 era; may be dated]
- WdFilter is an FSFilter Anti-Virus minifilter at altitude 328010. Pre/post callbacks feed a user-mode engine in MsMpEng.exe.
- It registers a process-creation notification. It builds a per-process context (ProcessCtx) with flags, applies exclusions, and messages MsMpEng. The flags route a process to a "trusted" or "untrusted" list (`MpSetTrustedProcess` / `MpSetUntrustedProcess`). The post defers what drives the decision to Part 2/3; I could not read that detail. So the process-trust mechanism exists in the driver, but I have NO confirmed rule for what makes a process trusted (signature, MAPS reputation, exclusion, MS-signed).
- A "copy cache" (`MpCopyCacheData`, entries keyed by PID/TID/filename/size/time) is cleaned up on process exit. The post does not explain its role. Plausibly related to Defender tracking copy operations [U].
- It resolves `FltRequestFileInfoOnCreateCompletion` and `SeGetCachedSigningLevel`. The latter is the cached signing level of images [B]. It is image-load oriented (launch scans), not obviously about files a process writes.
- A summary blog says WdFilter scans "on-write and on-execute" [C]. Treat as unverified.
- OSR thread [C]: Defender's data scan can cause cache-manager flushes that show up as writes from MsMpEng, via `FltCreateSectionForDataScan`. This is consistent with the "reopening a just-written file is very slow" observation: a scan needs the data flushed and mapped.

### 1.3 What I could NOT find (be honest)
- No document says Defender treats Microsoft-signed in-box tools (robocopy, xcopy, explorer) specially when copying. No document says Authenticode-signed third-party processes get cheaper file-scan treatment. Nothing public on the scan-result cache semantics (key, invalidation); it is generally understood to be file-identity + modification-based, but I found no source. [U]
- No benchmark comparing the same copy by different processes. Online benchmarks only show "Defender slows many-small-file ops" [C: WinDev GitHub issue 27, ~120k-file tar extraction taking ~6.5 min with RTP on; an unsourced claim that 60-70% of node_modules deletion time is Defender].

### 1.4 The one documented, AV-cooperative copy mechanism: NtCopyFileChunk [A]
- Windows 11 22H2+ added "trusted kernel-mode file copy" so "antivirus filters can determine whether they can defer or entirely skip scanning both the source and destination files during copy" [A, Learn km-file-copy].
- Mechanism: (a) at create time, `NtCreateFile` with `FILE_CONTAINS_EXTENDED_CREATE_INFORMATION` plus `EXTENDED_CREATE_INFORMATION.ExtendedCreateFlags` = `EX_CREATE_FLAG_FILE_SOURCE_OPEN_FOR_COPY (1)` or `EX_CREATE_FLAG_FILE_DEST_OPEN_FOR_COPY (2)` marks the file objects. (b) `NtCopyFileChunk(src, dst, event, iosb, len, srcOff, dstOff, srcKey, dstKey, flags)` does the read and write in the kernel. The IRPs get requestor mode KernelMode plus an IRP extension `IopCopyInformationType`. Filters call `FltGetCopyInformationFromCallbackData` / `COPY_INFORMATION` and can verify the source offset matches the write.
- The docs explicitly say the create flags alone are NOT trustworthy because "any user-mode process can provide these flags at create time". The kernel-issued chunk IRPs are the trusted part [A].
- Fast I/O is not used for this copy. `CopyFile` uses it for most copies; exceptions are cloud copies, SMB offload and ODX [A].
- Whether WdFilter actually skips scans on this path: Microsoft says it "enables" it for AVs, and says nothing about what Defender does. UNVERIFIED. It may be why CopyFile2 users (robocopy, Explorer) pay less than a hand-rolled write loop. Test T1 will answer it.
- User-mode callability: `NtCopyFileChunk` is exported by ntdll [L, string present] and the WDK header is in ntifs.h (min Windows 11 22H2) [A]. The WDK page does not state it is for user-mode use; phnt (m417z NtDoc) exposes it for Windows 11+. The WDK says `Flags` currently has no valid values; phnt says bit 0 is accepted (conflicting) [B]. There is no officially supported Win32 entry point. It is the engine under CopyFile2, so the stability risk is moderate (undocumented-for-user-mode API), and it should be feature-detected with a CopyFile2 fallback.
- The "24H2 kernel copy API" framing is wrong: it dates from 22H2. 24H2 brought block cloning on Dev Drive and CoW in Win32 CopyFile [A, Learn Dev Drive].
- Is calling NtCopyFileChunk evasion? No: the kernel performs the copy, so the destination bytes equal the source; the AV decides whether to skip. It is the sanctioned path (CopyFile itself uses it). Still, do not forge the create flags without using the chunk API.

---------------------------------------------------------------------------
## 2. Legitimate ways to lower AV overhead for a third-party copier

Excluded as out of scope: any exclusion, process-name spoofing, or running under another process.

| Option | Cost / availability | Evidence on AV overhead | Reliability |
|---|---|---|---|
| Use CopyFile2 / the kernel copy path with default flags | free | Strongest lever. Robocopy imports only CopyFile2 [L]. The AV-cooperative path is documented [A]. | A + L; effect size U |
| Azure Artifact Signing (ex Trusted Signing) | ~$9.99/month (Basic, ~5,000 signatures; $0.005 beyond) per Learn. The main pricing page shows placeholders, so verify in the calculator. Organizations: US, Canada, EU, UK. Individuals: US and Canada only. Billing starts at account creation. | Microsoft says no instant SmartScreen trust; reputation accrues over time with a consistent publisher identity [A]. No data on Defender file-scan cost. | A for facts, U for AV effect |
| OV cert | $150-300/yr, hardware/HSM key required since June 2023 | Same as above [A] | A |
| EV cert | $400+/yr | Since 2024 no instant SmartScreen bypass; "no longer justified" for that purpose [A] | A |
| SignPath Foundation (free OV-level signing for qualifying OSS) | free for OSS; apply | Learn mentions it [A]. Needs OSI licence, public repo and CI-built artifacts | A |
| Microsoft Store (MSIX) | free signing; store dev account | Microsoft re-signs. Warning-free install [A]. No documented effect on Defender RTP cost for a running process. | A for signing, U for AV effect |
| Submit to Microsoft Security Intelligence (WDSI) as a software developer | free | Microsoft recommends vendors do this for high Defender CPU [A, troubleshoot page]. Mechanism: cloud/allow classification. Effect size unknown. | A recommendation, U effect |
| Ship a signed installer + signed exe, keep a stable publisher identity across releases | | Builds reputation over time [A] | A |

Effect sizes: I found NO published data for how much signing or reputation reduces Defender's per-file cost on writes. What data exists:
- Python-signed (PSF) python.exe at 14 vs CopyWiz 21 vs robocopy 7 in your measurements. This is confounded (python probably does extra post-copy opens, section 0 point 3). It is weak evidence for signature value.
- Microsoft's only concrete signature statement is about launch-time scans of unsigned binaries [A].
- Treat signing as a plausible but unproven gain. Cheap to test (T3), so test before paying for anything.

Hard truth [U]: robocopy 7 vs CopyWiz 21 may be mostly (a) how copy is issued (copy-tagged path, access masks, ADS/EA/security queries, order of close and attribute set) and (b) process trust/BM telemetry. (a) is fixable; (b) is the part signing might move.

---------------------------------------------------------------------------
## 3. Concurrency collapse beyond ~16-24, and robocopy /MT:32

No source documents the collapse. Candidate mechanisms [U]:
1. MsMpEng's scan worker pool is bounded (typically by core count or a fixed small number). WdFilter's callbacks block waiting for MsMpEng. More concurrent opens than scan workers produces queueing inside Defender, and every blocked copy thread holds NTFS locks (directory, MFT record, file) while waiting. Throughput falls once the queue exceeds the engine's sustainable depth, and context-switching plus MsMpEng thread oversubscription adds overhead. Fits your 13 s collapse and the 6x slowdown from deferred CloseHandle on other threads.
2. NTFS serialization points: directory-level locks on creates in the same directory (pnpm trees have many files per dir), the MFT / allocation bitmap, and the USN/log. Pre-allocation increases the allocation work done in the create window. Plausible; no source found. [U]
3. Cache manager dirty-page throttling and the write-behind threshold: many threads writing many small files bursts dirty pages. [U]
- Other relevant ground truth: [C] OSR threads show WdFilter threads waiting in `FltCreateSectionForDataScan` while MsMpEng owns the work, including deadlock-like stalls.

Robocopy /MT:N [L + U]:
- Uses a private thread pool (`CreateThreadpool`, `SetThreadpoolThreadMaximum`, `CreateThreadpoolWork`/`SubmitThreadpoolWork`, cleanup group). Docs: /MT:n, 1-128, default 8 [A]. A Microsoft Q&A user saw robocopy.exe with 4 threads for /MT:1, /MT:8 and /MT:16 [C, one anecdote; unreliable since Task Manager samples].
- Windows thread pools only start another worker when the current ones are blocked or busy, up to the maximum. A copy that blocks in I/O keeps spawning workers, so up to N concurrent copies are possible, but only if each work item blocks. If the main thread only submits work items per file, the pool depth is bounded by how fast it enumerates and submits. I did NOT find any source or measurement that robocopy truly runs 32 copies at once. It is a hypothesis.
- Alternative explanation for robocopy not collapsing at /MT:32 [U]: every concurrent file operation costs ~3x less Defender work (7 vs 21 core-s), so the MsMpEng queue never saturates. The collapse threshold may be a Defender-CPU saturation threshold, not an NTFS one. Your own scaling test supports checking this: if the collapse threshold moves up when Defender work per file drops, that is the cause.
- Test T5 settles it.

---------------------------------------------------------------------------
## 4. Per-file overheads robocopy avoids (or may avoid)

Evidence is thin; most is inference. Given the Defender scale (1.1 ms/file) these are second-order.
- Directory enumeration: `NtQueryDirectoryFile` is imported by robocopy [L]. Raymond Chen / MS docs: `FIND_FIRST_EX_LARGE_FETCH` uses a larger buffer; best for full enumerations of a background thread [B]. `FindExInfoBasic` skips the short name (about 30% faster in one gist) [C]. Rigorous isolated numbers for LARGE_FETCH: not found. For 18.5k files in maybe ~2k dirs the enumeration is a small slice of 2.9 s [U].
- Relative handle opens (`NtOpenFile`/`NtCreateFile` with `RootDirectory`): robocopy imports `NtOpenFile` [L]; avoiding full-path resolution does reduce per-file lookups, but no benchmark found. Saves path-component parsing and per-component access checks. Tens of microseconds per file at most [U].
- `FILE_OPEN_FOR_BACKUP_INTENT`: `COPY_FILE_DIRECTORY` documents it for directory sources [A]. Backup intent changes access checks (SeBackup privilege), not obviously AV cost. Robocopy imports `BackupRead`/`BackupWrite` (for /B) [L]. No data.
- `\\?\` and path normalization: `RtlDosPathNameToNtPathName_U_WithStatus` is user-mode and cheap. Long-path `\\?\` prefix skips normalization, so it can only help slightly. No measurement found. [U]
- Do not guess: use ETW (File I/O + Defender provider) / Procmon to diff exact opens (T1).
- Things CopyFile2 does per file that a hand-rolled copy may do differently or extra [A, flags list]: ADS enumeration (opt-out via `COPY_FILE_SKIP_ALTERNATE_STREAMS`, Win10 19041+), requesting `WRITE_DAC` on the destination (opt-out via `COPY_FILE_DONT_REQUEST_DEST_WRITE_DAC`), ODX/offload attempt (opt-out via `COPY_FILE_NO_OFFLOAD`, "not generally recommended"), pre-allocation (opt-out via `COPY_FILE_DISABLE_PRE_ALLOCATION`). Whether robocopy passes any of these flags: unknown. Find out by tracing.

---------------------------------------------------------------------------
## 5. Newer Windows features (2023-2026) for many small files

- `CopyFile2` / `COPYFILE2_EXTENDED_PARAMETERS` flags [A]: see list above. New in the 2019-2022 era: `COPY_FILE_ENABLE_SPARSE_COPY` (22H2), `COPY_FILE_REQUEST_COMPRESSED_TRAFFIC` (SMB 3.1.1 only), `COPY_FILE_DIRECTORY`, `COPY_FILE_SKIP_ALTERNATE_STREAMS`, `COPY_FILE_DISABLE_PRE_ALLOCATION`, `COPY_FILE_ENABLE_LOW_FREE_SPACE_MODE` (no overlapped I/O; also disables offload). Nothing in the list gives an explicit "AV-trusted" or "defer scan" flag. Raymond Chen (2026-08-10): `COPY_FILE_NO_BUFFERING` must be passed in flags, not from the progress callback [B]. Unbuffered is for big files; for small files it likely hurts.
- Block cloning / Copy-on-Write [A]: Win32 `CopyFile` family uses block clone automatically on ReFS/Dev Drive (Windows 11 Moment 5 / 24H2 and Server 2025 per Learn/devblog). NTFS has no block cloning, so it does nothing for NTFS SSD to SSD. Cross-volume copies do not clone. If CopyWiz's target is a Dev Drive on the same volume, the gain is metadata-only copies and far less scan work [A+U]. Dev Drive build-time numbers: 32% (Dev Drive), 42% (with CoW) on one repo [B].
- Dev Drive performance mode (async scan) [A]: the biggest documented Defender-side lever, but it is a user's volume choice, not something CopyWiz can enable. CopyWiz can detect it and tell the user ("`fsutil devdrv query`"); note performance mode doesn't help high MsMpEng CPU per Microsoft.
- IoRing [B]: write and flush ops were added after the initial 21H2 read-only version (windows-internals.com: "two new operations are now supported - write and flush"; `BuildIoRingWriteFile`). The official `IORING_VERSION` enum lists versions 1-4, min build 22000, and says to check `IORING_INFO.IoRingVersion` for supported ops [A]. IoRing has no create/open/close/copy ops that I found, so it cannot reduce per-file open/close cost, which is where Defender hooks in. Low value for this workload. (Claims that 24H2 restricts some ring ops came from a third-party exploitation wiki [C].)
- SMB compression/compounding: only for remote shares. Irrelevant for local SSD to SSD.
- `NtCopyFileChunk`: see 1.4 (Windows 11 22H2+, not a 24H2 addition).

---------------------------------------------------------------------------
## Top 5 actionable ideas, ranked by expected gain

Rank 1: Trace both tools and diff them, then make CopyWiz issue the identical open/close/flag sequence (largest expected gain: could recover most of the 21 to 7 Defender core-s, ~0.3-0.5 s wall).
Rank 2: Use CopyFile2 (not CopyFileExW and not the write loop) and set flags deliberately.
Rank 3: Sign with a real OV-equivalent identity and submit to WDSI (unknown gain; may be 0 to large).
Rank 4: Concurrency governor tuned to Defender queue depth (cap or adapt around 12-16, not 8 fixed or 32).
Rank 5: Direct NtCopyFileChunk pipeline with relative NT opens and large-buffer enumeration (small gain, higher risk).

See the reply summary for the how-to-test for each. Details:

T1 (diff the two tools; do this first)
- Run each tool on a fresh, identical copy of the source tree so the Defender scan cache for source files is not warmed by the previous tool (randomize tool order and repeat; also test source being freshly written vs. old, since results for unchanged files can be cached) [U].
- Record `New-MpPerformanceRecording` around each run, then `Get-MpPerformanceReport -TopScans -TopProcesses -TopPaths -Raw`. Compare per-process scan COUNT, per-file scan count and reasons for CopyWiz vs robocopy. 21 vs 7 core-s with 18.5k files means ~1.1 vs ~0.38 ms/file; check whether it is more scans per file or longer scans.
- Procmon (or ETW file provider) filtered to the process: list per file the operations, access masks (look at `WRITE_DAC`/`WRITE_OWNER`, `ACCESS_SYSTEM_SECURITY`), create options (backup intent, sequential), share modes, stream/EA/security queries, FSCTL_OFFLOAD_READ, close order. Note Procmon's own filter driver adds cost, so use it only for the sequence, not for timing.
- Success criterion: identical per-file sequences, then Defender core-s converge.

T2 (flag matrix on CopyFile2)
- Minimal harness: CopyFile2 per file with the progress callback setting times on the handle. Matrix: default / `SKIP_ALTERNATE_STREAMS` / `DONT_REQUEST_DEST_WRITE_DAC` / `NO_OFFLOAD` / combinations / `DISABLE_PRE_ALLOCATION` (expected worse: confirms pre-allocation). Measure Defender core-s via performance counters/`Get-MpPerformanceReport` and wall time with 8 workers. At least 5 runs, cold and warm, alternating with robocopy as the control.

T3 (is it process identity?) Diagnostic only; never ship these.
- Build one binary that does the CopyFile2 loop. Run (a) unsigned, (b) signed with a throwaway self-signed cert, (c) signed with a real cert from Azure Artifact Signing or SignPath (after approval), (d) copied/renamed `robocopy.exe` (still MS-signed) to check whether path or name matters. If (a), (b), (c) are identical, signing is not the lever.
- Ceiling probes: add a temporary Defender process exclusion for the test exe (admin, on the test machine only) to see Defender's lowest cost; copy to a trusted Dev Drive to see performance mode. If neither is far below robocopy's 7 core-s, the gap is call pattern, not trust.

T4 (concurrency governor)
- Sweep workers 4, 6, 8, 12, 16, 20, 24, 32 with CopyFile2 (after T1/T2 changes) and with a threadpool-like pool. Track wall time, MsMpEng CPU, and per-file latency tail. Implement a controller that backs off when per-file latency (mostly open/close with Defender) rises above a threshold (AIMD). Also verify robocopy's true concurrency: ETW CSwitch/thread count, or Procmon count of overlapping opens per TID at /MT:8, 16, 32.

T5 (NtCopyFileChunk direct)
- Prototype: NtOpenFile/NtCreateFile with `RootDirectory` (relative to a held directory handle), `EX_CREATE_FLAG_FILE_*_OPEN_FOR_COPY` plus `NtCopyFileChunk` over async handles with a completion port. Pre-size via `NtSetInformationFile(FileEndOfFileInformation/FileAllocationInformation)`. Set times on the handle. Compare against CopyFile2 with the same trace/measurements. Enumerate with `NtQueryDirectoryFileEx` into a 64-256 KB buffer. Ship only if it beats CopyFile2 by more than noise, and keep CopyFile2 as fallback (Windows 11 22H2+ only).

---------------------------------------------------------------------------
## Sources
[A] https://learn.microsoft.com/en-us/defender-endpoint/microsoft-defender-endpoint-antivirus-performance-mode
[A] https://learn.microsoft.com/en-us/windows/dev-drive/
[A] https://learn.microsoft.com/en-us/defender-endpoint/troubleshoot-performance-issues
[A] https://learn.microsoft.com/en-us/defender-endpoint/tune-performance-defender-antivirus and /performance-analyzer-reference
[A] https://learn.microsoft.com/en-us/windows-hardware/drivers/ifs/km-file-copy
[A] https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/ntifs/nf-ntifs-ntcopyfilechunk
[A] https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/wdm/ns-wdm-extended_create_information
[A] https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/fltkernel/nf-fltkernel-fltgetcopyinformationfromcallbackdata
[A] https://learn.microsoft.com/en-us/windows/win32/api/winbase/ns-winbase-copyfile2_extended_parameters
[A] https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/code-signing-options (updated 2026-11-10)
[A] https://learn.microsoft.com/en-us/windows-server/administration/windows-commands/robocopy (/MT 1-128, default 8)
[A] https://learn.microsoft.com/en-us/windows/win32/api/ntioring_x/ne-ntioring_x-ioring_version
[B] https://devblogs.microsoft.com/engineering-at-microsoft/copy-on-write-in-win32-api-early-access/
[B] https://devblogs.microsoft.com/oldnewthing/20260810-00/?p=112600/ (COPY_FILE_NO_BUFFERING)
[B] https://devblogs.microsoft.com/oldnewthing/?p=2843 (FIND_FIRST_EX_LARGE_FETCH)
[B] https://n4r1b.com/posts/2020/01/dissecting-the-windows-defender-driver-wdfilter-part-1/ (Parts 2/3 not read in detail)
[B] https://ntdoc.m417z.com/ntcopyfilechunk
[B] https://windows-internals.com/one-year-to-i-o-ring-what-changed/
[C] https://github.com/microsoft/WinDev/issues/27
[C] https://community.osr.com/discussion/284887/hide-minifilter-write-operations and https://community.osr.com/discussion/293875/wdfilter-deadlocks-with-fltcreatesectionfordatascan
[C] https://learn.microsoft.com/en-us/answers/questions/115875/robocopy-multithread-option-not-working-as-expecte
[C] https://dev.to/prashant_patil_49/why-deleting-nodemodules-takes-forever-on-windows-1h73 (60-70% claim, unsourced)
[L] strings scan of C:\Windows\System32\{robocopy.exe, ntdll.dll, KernelBase.dll}, build 10.0.26200.9711

Not fetched or failed: the JetBrains Rider/ReSharper "how Microsoft helped fix" post (HTTP 403); a direct Learn page for the Azure Artifact Signing pricing (placeholder prices only); n4r1b Parts 2/3 details.
