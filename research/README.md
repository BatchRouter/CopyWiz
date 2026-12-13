# CopyWiz research

CopyWiz uses different copy strategies for one large file and for trees of small files. The project notes document the ideas investigated. The experiment log and data record the measurements used to choose defaults.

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

Historical local results cover Windows copy trials and include workload, route, timing method and incomplete-output labels. The benchmark page describes the hardware, verification, limitations and a reproduction procedure with generated inputs. [Experiment log](../FINDINGS.md) · [Baseline CSV](../site/results/windows-baseline.csv) · [Benchmark method and reproduction](https://batchrouter.github.io/CopyWiz/research.html) · [Benchmark harness](../bench/bench.py)

Read the [CopyWiz collection in CoreWiz](https://github.com/BatchRouter/CoreWiz/tree/main/research/copywiz) for the corresponding study, evidence and sources in the suite research archive. [Download the CopyWiz study (PDF)](https://raw.githubusercontent.com/BatchRouter/CoreWiz/main/research/copywiz/copywiz-file-copy-study.pdf)
