<p align="center"><img src="../.github/wiz-mark.svg" width="64" height="64" alt="CopyWiz"></p>

# CopyWiz research

[CopyWiz](../README.md) / Research

The engineering notes explain which transfer techniques CopyWiz evaluated and why it chooses different paths for large files and small-file trees. To compare the historical Windows results or reproduce the benchmark method, go directly to the [results table](https://batchrouter.github.io/CopyWiz/research.html#benchmark-results) or the [harness instructions](https://batchrouter.github.io/CopyWiz/research.html#reproduce).

## Project notes

| Report | Scope |
| --- | --- |
| [Windows copy APIs and performance](windows_copy_speed.md) | Native copy, pre-allocation, metadata overhead, file enumeration and comparison with existing Windows tools. |
| [Windows small-file analysis](windows_gap_deep_dive.md) | The observed gap with robocopy, Windows copy paths and the evidence and hypotheses about scanning and concurrency. |
| [Linux and macOS copy research](linux_macos_copy_speed.md) | Copy-on-write clones, native copy interfaces and file I/O strategies on Linux and macOS. |
| [HDD and NAS transfer research](hdd_nas_algorithms.md) | Small-file latency, overlapping work, SMB transfers and ideas for adjusting concurrency. |

## Published papers

The HDD and NAS report discusses these third-party studies of file transfer on research networks. Their measurements apply to the authors' workloads and systems.

| Paper | Contribution |
| --- | --- |
| [Falcon · IEEE TPDS, 2023](https://doi.org/10.1109/TPDS.2023.3282872) | Arifuzzaman, Bockelman, Basney and Arslan tune transfer parallelism online to balance throughput, overhead and fairness. The earlier conference version is [Online Optimization of File Transfers in High-Speed Networks, SC21](https://doi.org/10.1145/3458817.3476208). |
| [Marlin · ACM ICS, 2023](https://doi.org/10.1145/3577193.3593722) | Arifuzzaman and Arslan tune read, network and write parallelism separately. The manuscript is available as [public full text](https://par.nsf.gov/servlets/purl/10514952). |

The separate 2025 AutoMDT follow-up is [Modular Architecture for High-Performance and Low Overhead Data Transfers](https://doi.org/10.1145/3731599.3767446).

## CopyWiz measurements

The baseline CSV transcribes published medians and records the workload, storage route, timing metric and incomplete output. The original source fixtures and individual SQLite observations were local to the trials. The harness guide uses fresh generated inputs with similar workload shapes. [Experiment log](../FINDINGS.md) · [Baseline CSV](../site/results/windows-baseline.csv) · [Benchmark harness](../bench/bench.py)

Read the [CopyWiz collection in CoreWiz](https://github.com/BatchRouter/CoreWiz/tree/main/research/copywiz) for the corresponding study, evidence and sources in the suite research archive. [Download the CopyWiz study (PDF)](https://raw.githubusercontent.com/BatchRouter/CoreWiz/main/research/copywiz/copywiz-file-copy-study.pdf)
